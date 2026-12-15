import AppKit

/// Self-updates from the latest release (`crates/dbm-update`). A found
/// build is prepared while the app keeps running: the bridge downloads it and
/// verifies its minisign signature, and this class unpacks it and checks
/// Apple's code signature. "Restart to update" then only swaps the app bundle
/// once DBM exits and reopens it; quitting with a prepared build swaps it in
/// without reopening, so the next launch is the new version. Development
/// builds have no build number and never check.
final class Updater {
    enum State {
        case idle
        case checking
        case upToDate
        /// Found and still downloading in the background.
        case available([String: Any])
        /// Downloaded and verified: restarting only swaps it in.
        case ready([String: Any])
        /// The user chose to update; the app restarts once it is prepared.
        case installing
        case failed(String)
    }

    private(set) var state = State.idle { didSet { onChange?() } }
    var onChange: (() -> Void)?
    /// Opens What's new with highlights this install has not shown yet.
    var onWhatsNew: (([[String: Any]]) -> Void)?
    /// An install failed; the app shows the error with the download fallback.
    var onInstallFailed: ((String) -> Void)?
    /// The update is staged and the app is about to exit: save open tabs.
    var beforeRestart: (() -> Void)?
    /// Where to download Anybase by hand when an update can't install itself.
    static let downloadPage = URL(string: "https://anyba.se")!
    /// The newest build whose release highlights this install has shown.
    private static let acknowledgedKey = "DBMWhatsNewAcknowledgedBuild"
    let currentBuild: Int?
    private var timer: Timer?
    private var checkInFlight = false
    /// The newest build a check found, prepared in the background.
    private var target: [String: Any]?
    /// The build being downloaded, unpacked, and verified now.
    private var preparing: Int?
    /// `target`, staged: the verified app bundle and its private folder.
    private var prepared: (build: Int, app: URL, directory: URL)?
    /// The user chose to update: restart once `target` is prepared.
    private var restartWhenReady = false

    init() {
        if case .success(let value) = Bridge.helper(["command": "updateCurrent"]), let build = value as? NSNumber {
            currentBuild = build.intValue
        } else {
            currentBuild = nil
        }
    }

    var enabled: Bool { currentBuild != nil }

    /// True when a signed release build was opened directly from a mounted disk
    /// image or macOS App Translocation instead of an Applications folder.
    /// Finder owns moving the bundle and clearing Gatekeeper translocation, so
    /// we guide the user instead of copying ourselves.
    static func launchedFromDiskImage(
        bundle: URL = Bundle.main.bundleURL,
        home: URL = FileManager.default.homeDirectoryForCurrentUser
    ) -> Bool {
        let resolved = bundle.standardizedFileURL.resolvingSymlinksInPath()
        let components = resolved.pathComponents
        let locations = [
            URL(fileURLWithPath: "/Applications", isDirectory: true),
            home.appendingPathComponent("Applications", isDirectory: true),
        ]
        let inApplications = locations.contains { location in
            let root = location.standardizedFileURL.resolvingSymlinksInPath().pathComponents
            return components.count > root.count && Array(components.prefix(root.count)) == root
        }
        if inApplications { return false }
        let path = resolved.path
        if path.contains("/AppTranslocation/") || path.hasPrefix("/Volumes/") {
            return true
        }
        return !FileManager.default.isWritableFile(atPath: resolved.deletingLastPathComponent().path)
    }

    /// Prompts the user to install Anybase in Applications when a release build
    /// is opened straight from the disk image. Returns false when the user
    /// chose to quit and install it first.
    func confirmInstallLocation() -> Bool {
        guard enabled, Self.launchedFromDiskImage() else { return true }
        let alert = NSAlert()
        alert.messageText = "Move Anybase to Applications"
        alert.informativeText = "Anybase is running from the disk image, so automatic updates can’t install.\n\nDrag Anybase onto the Applications folder in the disk image, eject the disk image, then open Anybase from Applications."
        alert.addButton(withTitle: "Quit")
        alert.addButton(withTitle: "Open Applications")
        alert.addButton(withTitle: "Continue Anyway")
        NSApp.activate(ignoringOtherApps: true)
        switch alert.runModal() {
        case .alertFirstButtonReturn:
            NSApp.terminate(nil)
            return false
        case .alertSecondButtonReturn:
            let manager = FileManager.default
            var destination = URL(fileURLWithPath: "/Applications", isDirectory: true)
            if !manager.isWritableFile(atPath: destination.path) {
                destination = manager.homeDirectoryForCurrentUser.appendingPathComponent("Applications", isDirectory: true)
                try? manager.createDirectory(at: destination, withIntermediateDirectories: true)
            }
            NSWorkspace.shared.open(destination)
            NSApp.terminate(nil)
            return false
        default:
            return true
        }
    }

    /// Checks shortly after launch and every 30 minutes, quietly.
    func start() {
        guard enabled else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + 5) { [weak self] in self?.check(quiet: true) }
        timer = Timer.scheduledTimer(withTimeInterval: 30 * 60, repeats: true) { [weak self] _ in
            self?.check(quiet: true)
        }
        timer?.tolerance = 60
    }

    /// A quiet check only surfaces a found update; a manual one also reports
    /// "Up to date" and errors.
    func check(quiet: Bool = false) {
        guard !checkInFlight else { return }
        switch state {
        case .checking, .installing: return
        default: break
        }
        checkInFlight = true
        if !quiet { state = .checking }
        DispatchQueue.global(qos: .utility).async {
            let reply = Bridge.helper(["command": "updateCheck"])
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                self.checkInFlight = false
                if case .installing = self.state { return }
                // A quiet check that finds nothing leaves the control as it was.
                switch reply {
                case .success(let value):
                    if let update = value as? [String: Any] {
                        self.offer(update)
                    } else if !quiet {
                        self.state = self.target == nil ? .upToDate : self.settled
                    }
                case .failure(let error):
                    if !quiet { self.state = .failed(error.localizedDescription) }
                }
            }
        }
    }

    /// Shows a found build and starts preparing it.
    private func offer(_ update: [String: Any]) {
        setTarget(update)
        state = settled
        prepare()
    }

    /// What the control shows once a check settles: the found build, or
    /// nothing.
    private var settled: State {
        guard let target else { return .idle }
        return prepared == nil ? .available(target) : .ready(target)
    }

    private static func build(_ update: [String: Any]) -> Int {
        (update["build"] as? NSNumber)?.intValue ?? 0
    }

    private func setTarget(_ update: [String: Any]) {
        if let target, Self.build(target) != Self.build(update) { discardPrepared() }
        target = update
    }

    private func discardPrepared() {
        if let prepared { try? FileManager.default.removeItem(at: prepared.directory) }
        prepared = nil
    }

    /// Swapping the bundle needs a folder this user can write to.
    private var canInstall: Bool {
        FileManager.default.isWritableFile(atPath: Bundle.main.bundleURL.deletingLastPathComponent().path)
    }

    /// Whether the build is staged; the review then offers Restart.
    var isPrepared: Bool { prepared != nil }

    /// Downloads, unpacks, and verifies `target` off the main thread, unless
    /// it is already prepared or a download is running (whose result starts
    /// the next one).
    private func prepare() {
        guard let update = target, preparing == nil, prepared == nil, canInstall else { return }
        let build = Self.build(update)
        preparing = build
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("dbm-native-update-\(UUID().uuidString)")
        DispatchQueue.global(qos: .utility).async {
            let result = Result { try Updater.stage(update, in: directory) }
            DispatchQueue.main.async { [weak self] in
                self?.finishPreparing(build, directory: directory, result: result)
            }
        }
    }

    private func finishPreparing(_ build: Int, directory: URL, result: Result<URL, Error>) {
        preparing = nil
        let wanted = target.map(Self.build) == build
        switch result {
        case .success(let app) where wanted:
            prepared = (build, app, directory)
            if restartWhenReady {
                restart()
            } else if case .checking = state {
                // The check's result shows it.
            } else {
                state = settled
            }
        case .success:
            // A newer build was found meanwhile: prepare that one instead.
            try? FileManager.default.removeItem(at: directory)
            prepare()
        case .failure(let error) where wanted:
            // Preparing on its own fails quietly and the next check tries
            // again; after the user chose to update, the error is shown.
            guard restartWhenReady else { return }
            restartWhenReady = false
            state = .failed(error.localizedDescription)
            onInstallFailed?(error.localizedDescription)
        case .failure:
            prepare()
        }
    }

    /// The user chose to update: restart into it as soon as it is
    /// prepared, which it usually already is.
    func install(_ update: [String: Any]) {
        if case .installing = state { return }
        guard canInstall else {
            let message = "Move Anybase into a folder you can write to, such as Applications, to update it."
            state = .failed(message)
            onInstallFailed?(message)
            return
        }
        // The review just showed these highlights; the restarted build should
        // not open them again.
        if update["highlights"] is [Any] {
            acknowledge(Self.build(update))
        }
        setTarget(update)
        state = .installing
        restartWhenReady = true
        if prepared != nil { restart() } else { prepare() }
    }

    /// Swaps the prepared bundle in once this process exits and reopens it.
    private func restart() {
        guard let prepared else { return }
        guard FileManager.default.fileExists(atPath: prepared.app.path) else {
            // macOS cleared the temporary folder meanwhile: prepare it again.
            self.prepared = nil
            prepare()
            return
        }
        do {
            try Self.scheduleSwap(app: prepared.app, in: prepared.directory, current: Bundle.main.bundleURL, reopen: true)
        } catch {
            restartWhenReady = false
            state = .failed(error.localizedDescription)
            onInstallFailed?(error.localizedDescription)
            return
        }
        // Open tabs come back in the restarted build.
        beforeRestart?()
        exit(0)
    }

    /// Quitting with a prepared build swaps it in once this process exits,
    /// without reopening, so the next launch is the new version. Silent: if
    /// the swap fails, the old copy stays and the next check offers the
    /// update again.
    func installOnQuit() {
        guard let prepared, FileManager.default.fileExists(atPath: prepared.app.path) else { return }
        try? Self.scheduleSwap(app: prepared.app, in: prepared.directory, current: Bundle.main.bundleURL, reopen: false)
    }

    // MARK: What's new

    /// A first launch only records the installed build; after an update, the
    /// highlights it has not shown yet open once.
    func startWhatsNew() {
        guard let currentBuild else { return }
        guard let seen = UserDefaults.standard.object(forKey: Self.acknowledgedKey) as? Int else {
            acknowledge(currentBuild)
            return
        }
        guard seen < currentBuild else { return }
        loadWhatsNew(after: seen) { [weak self] result in
            // A failed quiet fetch tries again next launch.
            guard case .success(let days) = result else { return }
            if days.isEmpty {
                self?.acknowledge(currentBuild)
            } else {
                self?.onWhatsNew?(days)
            }
        }
    }

    /// Highlighted releases built after `build` up to this one, grouped by
    /// UTC day, newest first.
    func loadWhatsNew(after build: Int, completion: @escaping (Result<[[String: Any]], Error>) -> Void) {
        DispatchQueue.global(qos: .utility).async {
            let reply = Bridge.helper(["command": "whatsNew", "after": build]).map { $0 as? [[String: Any]] ?? [] }
            DispatchQueue.main.async { completion(reply) }
        }
    }

    /// Records that highlights up to `build` (this one by default) were shown.
    func acknowledge(_ build: Int? = nil) {
        guard let build = build ?? currentBuild else { return }
        let defaults = UserDefaults.standard
        if let seen = defaults.object(forKey: Self.acknowledgedKey) as? Int, seen >= build { return }
        defaults.set(build, forKey: Self.acknowledgedKey)
    }

    /// Downloads, unpacks, and verifies the update in `directory`,
    /// returning the new app bundle. A failure removes the folder.
    private static func stage(_ update: [String: Any], in directory: URL) throws -> URL {
        do {
            let value = try Bridge.helper(["command": "updateDownload", "update": update, "directory": directory.path]).get()
            guard let archive = value as? String else {
                throw BridgeFailure(message: "The update download returned no file.")
            }
            let app: URL
            if archive.hasSuffix(".app") {
                // A patch update rebuilt the app itself from this copy, file by file.
                app = URL(fileURLWithPath: archive, isDirectory: true)
            } else {
                let unpacked = directory.appendingPathComponent("unpacked")
                try run("/usr/bin/ditto", ["-x", "-k", archive, unpacked.path])
                let contents = try FileManager.default.contentsOfDirectory(at: unpacked, includingPropertiesForKeys: nil)
                guard let found = contents.first(where: { $0.pathExtension == "app" }) else {
                    throw BridgeFailure(message: "The update archive does not contain the app.")
                }
                app = found
            }
            // Apple's signature on top of the release key's: the new bundle must
            // be intact and Developer ID signed.
            try run("/usr/bin/codesign", ["--verify", "--deep", "--strict", app.path])
            return app
        } catch {
            try? FileManager.default.removeItem(at: directory)
            throw error
        }
    }

    private static func run(_ tool: String, _ arguments: [String]) throws {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: tool)
        process.arguments = arguments
        try process.run()
        process.waitUntilExit()
        guard process.terminationStatus == 0 else {
            throw BridgeFailure(message: "The update could not be prepared (\(URL(fileURLWithPath: tool).lastPathComponent) failed).")
        }
    }

    /// Starts a script that swaps the verified `app` in once this process
    /// exits and, with `reopen`, opens it. If the move fails, the old copy is
    /// put back.
    private static func scheduleSwap(app: URL, in directory: URL, current: URL, reopen: Bool) throws {
        let script = """
        while kill -0 "$DBM_PID" 2>/dev/null; do sleep 0.2; done
        rm -rf "$DBM_OLD"
        if mv "$DBM_CURRENT" "$DBM_OLD"; then
          if mv "$DBM_NEW" "$DBM_CURRENT"; then rm -rf "$DBM_OLD"; else mv "$DBM_OLD" "$DBM_CURRENT"; fi
        fi
        rm -rf "$DBM_STAGE"
        if [ "$DBM_REOPEN" = 1 ]; then /usr/bin/open -n "$DBM_CURRENT"; fi
        """
        let swap = Process()
        swap.executableURL = URL(fileURLWithPath: "/bin/sh")
        swap.arguments = ["-c", script]
        swap.environment = [
            "DBM_PID": String(ProcessInfo.processInfo.processIdentifier),
            "DBM_CURRENT": current.path,
            "DBM_NEW": app.path,
            "DBM_OLD": current.path + ".previous",
            "DBM_STAGE": directory.path,
            "DBM_REOPEN": reopen ? "1" : "0",
            "PATH": "/usr/bin:/bin",
        ]
        try swap.run()
    }

    /// The top bar button's label, as the desktop's `UpdateControl` words it.
    var label: String {
        switch state {
        case .idle: return ""
        case .checking: return "Checking…"
        case .upToDate: return "Up to date"
        case .available(let update): return "Update to v\(string(update["version"]))"
        case .ready: return "Restart to update"
        case .installing: return "Installing…"
        case .failed: return "Retry update"
        }
    }

    var versionLabel: String {
        "Version \(Bundle.main.object(forInfoDictionaryKey: "DBMVersion") as? String ?? "build \(currentBuild ?? 0)")"
    }
}
