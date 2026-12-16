import AppKit

protocol QueryHost: TableHost {
    func runQuery(_ tab: WorkTab, sql: String, refresh: Bool)
    func exportQueryResult(_ tab: WorkTab)
    func engine(of tab: WorkTab) -> Engine
    func history(for tab: WorkTab) -> [[String: Any]]
    func isRunning(_ tab: WorkTab) -> String?
}

/// Scrollable Graphite completion list drawn inside `CompletionPopup`.
private final class CompletionListView: NSView {
    static let rowHeight: CGFloat = 24
    static let maxVisibleRows: Int = 9

    var items: [Helpers.CompletionItem] = [] {
        didSet {
            selectedIndex = 0
            hoveredIndex = -1
            let height = max(Self.rowHeight, CGFloat(items.count) * Self.rowHeight)
            frame = NSRect(x: 0, y: 0, width: bounds.width, height: height)
            needsDisplay = true
        }
    }
    var selectedIndex: Int = 0
    private var hoveredIndex: Int = -1
    var onPick: ((Int) -> Void)?

    private static let labelAttributes: [NSAttributedString.Key: Any] = [
        .font: Graphite.mono(12.5),
        .foregroundColor: Graphite.text,
        .paragraphStyle: Graphite.truncateLeft,
    ]
    private static let selectedLabelAttributes: [NSAttributedString.Key: Any] = [
        .font: Graphite.mono(12.5),
        .foregroundColor: NSColor.white,
        .paragraphStyle: Graphite.truncateLeft,
    ]
    private static let detailAttributes: [NSAttributedString.Key: Any] = [
        .font: Graphite.mono(11),
        .foregroundColor: Graphite.faint,
        .paragraphStyle: Graphite.truncateRight,
    ]
    private static let selectedDetailAttributes: [NSAttributedString.Key: Any] = [
        .font: Graphite.mono(11),
        .foregroundColor: NSColor(white: 1, alpha: 0.78),
        .paragraphStyle: Graphite.truncateRight,
    ]

    override var isFlipped: Bool { true }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        for area in trackingAreas { removeTrackingArea(area) }
        addTrackingArea(NSTrackingArea(
            rect: bounds,
            options: [.mouseMoved, .mouseEnteredAndExited, .activeAlways, .inVisibleRect],
            owner: self,
            userInfo: nil
        ))
    }

    func select(_ index: Int) {
        guard !items.isEmpty else { return }
        let count = items.count
        let next = ((index % count) + count) % count
        if next != selectedIndex {
            let old = selectedIndex
            selectedIndex = next
            setNeedsDisplay(rowRect(old))
            setNeedsDisplay(rowRect(next))
        }
        scrollToVisible(rowRect(selectedIndex))
    }

    private func rowRect(_ index: Int) -> NSRect {
        NSRect(x: 0, y: CGFloat(index) * Self.rowHeight, width: bounds.width, height: Self.rowHeight)
    }

    private func rowIndex(at point: NSPoint) -> Int? {
        guard point.y >= 0 else { return nil }
        let idx = Int(point.y / Self.rowHeight)
        return idx >= 0 && idx < items.count ? idx : nil
    }

    override func mouseMoved(with event: NSEvent) {
        let point = convert(event.locationInWindow, from: nil)
        let next = rowIndex(at: point) ?? -1
        if next != hoveredIndex {
            let old = hoveredIndex
            hoveredIndex = next
            if old >= 0 { setNeedsDisplay(rowRect(old)) }
            if next >= 0 { setNeedsDisplay(rowRect(next)) }
        }
    }

    override func mouseExited(with event: NSEvent) {
        if hoveredIndex >= 0 {
            let old = hoveredIndex
            hoveredIndex = -1
            setNeedsDisplay(rowRect(old))
        }
    }

    override func mouseDown(with event: NSEvent) {
        let point = convert(event.locationInWindow, from: nil)
        if let idx = rowIndex(at: point) {
            selectedIndex = idx
            onPick?(idx)
        }
    }

    static func preferredWidth(for items: [Helpers.CompletionItem]) -> CGFloat {
        var widest: CGFloat = 280
        for item in items.prefix(24) {
            let labelWidth = ceil((item.label as NSString).size(withAttributes: Self.labelAttributes).width)
            let detailWidth: CGFloat = item.detail.isEmpty
                ? 0
                : ceil((item.detail as NSString).size(withAttributes: Self.detailAttributes).width) + 16
            widest = max(widest, labelWidth + detailWidth + 28)
        }
        return min(widest, 540)
    }

    override func draw(_ dirtyRect: NSRect) {
        guard !items.isEmpty else { return }
        let first = max(0, Int(floor(dirtyRect.minY / Self.rowHeight)))
        let last = min(items.count - 1, Int(ceil(dirtyRect.maxY / Self.rowHeight)))
        guard first <= last else { return }
        let width = bounds.width
        for index in first...last {
            let item = items[index]
            let rect = rowRect(index)
            let isSelected = index == selectedIndex
            if isSelected {
                Graphite.accentStrong.setFill()
                NSBezierPath(roundedRect: rect, xRadius: 4, yRadius: 4).fill()
            } else if index == hoveredIndex {
                Graphite.hoverWash.setFill()
                NSBezierPath(roundedRect: rect, xRadius: 4, yRadius: 4).fill()
            }
            let detail = item.detail as NSString
            let detailMax = max(60, width * 0.42)
            let detailWidth: CGFloat = item.detail.isEmpty
                ? 0
                : min(detailMax, ceil(detail.size(withAttributes: Self.detailAttributes).width))
            let labelWidth = max(40, width - 16 - (detailWidth > 0 ? detailWidth + 10 : 0))
            let labelRect = NSRect(x: 8, y: rect.minY + 4, width: labelWidth, height: 16)
            (item.label as NSString).draw(
                in: labelRect,
                withAttributes: isSelected ? Self.selectedLabelAttributes : Self.labelAttributes
            )
            if detailWidth > 0 {
                let detailRect = NSRect(x: width - 8 - detailWidth, y: rect.minY + 5, width: detailWidth, height: 15)
                detail.draw(
                    in: detailRect,
                    withAttributes: isSelected ? Self.selectedDetailAttributes : Self.detailAttributes
                )
            }
        }
    }
}

/// Non-activating Graphite popover floating beside the SQL editor caret.
private final class CompletionPopup {
    private let panel: NSPanel
    private let scrollView: NSScrollView
    private let listView: CompletionListView
    private weak var attachedParent: NSWindow?

    var isOpen: Bool { panel.isVisible }
    var selectedIndex: Int { listView.selectedIndex }
    var onPick: ((Int) -> Void)? {
        get { listView.onPick }
        set { listView.onPick = newValue }
    }

    init() {
        let panel = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 320, height: 120),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: true
        )
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.hidesOnDeactivate = true
        panel.becomesKeyOnlyIfNeeded = true
        panel.level = .popUpMenu

        let container = NSView(frame: NSRect(x: 0, y: 0, width: 320, height: 120))
        container.wantsLayer = true
        container.autoresizingMask = [.width, .height]
        container.layer?.backgroundColor = Graphite.popover.cgColor
        container.layer?.borderColor = Graphite.borderStrong.cgColor
        container.layer?.borderWidth = 1
        container.layer?.cornerRadius = 6
        container.layer?.masksToBounds = true

        let listView = CompletionListView(frame: NSRect(x: 0, y: 0, width: 312, height: 24))
        let scrollView = NSScrollView(frame: NSRect(x: 4, y: 4, width: 312, height: 112))
        scrollView.autoresizingMask = [.width, .height]
        scrollView.drawsBackground = false
        scrollView.hasVerticalScroller = true
        scrollView.hasHorizontalScroller = false
        scrollView.autohidesScrollers = true
        scrollView.scrollerStyle = .overlay
        scrollView.documentView = listView

        container.addSubview(scrollView)
        panel.contentView = container

        self.panel = panel
        self.scrollView = scrollView
        self.listView = listView
    }

    deinit {
        close()
    }

    func show(items: [Helpers.CompletionItem], caretScreenRect: NSRect, parent: NSWindow) {
        let visibleRows = min(items.count, CompletionListView.maxVisibleRows)
        let screenFrame = (parent.screen ?? NSScreen.main)?.visibleFrame
            ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let maxWidth = max(220, min(540, screenFrame.width - 16))
        let popupWidth = min(CompletionListView.preferredWidth(for: items), maxWidth)
        let popupHeight = CGFloat(visibleRows) * CompletionListView.rowHeight + 8
        let pad: CGFloat = 6
        let x = min(
            max(caretScreenRect.minX, screenFrame.minX + pad),
            max(screenFrame.minX + pad, screenFrame.maxX - popupWidth - pad)
        )
        let belowY = caretScreenRect.minY - popupHeight - 2
        let aboveY = caretScreenRect.maxY + 2
        let y: CGFloat
        if belowY >= screenFrame.minY + pad {
            y = belowY
        } else if aboveY + popupHeight <= screenFrame.maxY - pad {
            y = aboveY
        } else {
            y = max(screenFrame.minY + pad, min(belowY, screenFrame.maxY - popupHeight - pad))
        }
        panel.setFrame(NSRect(x: x, y: y, width: popupWidth, height: popupHeight), display: true)
        listView.frame = NSRect(x: 0, y: 0, width: popupWidth - 8, height: CGFloat(items.count) * CompletionListView.rowHeight)
        listView.items = items
        scrollView.documentView?.scroll(.zero)
        if attachedParent !== parent {
            if let old = attachedParent { old.removeChildWindow(panel) }
            parent.addChildWindow(panel, ordered: .above)
            attachedParent = parent
        }
        panel.orderFront(nil)
    }

    func moveSelection(by delta: Int) {
        listView.select(listView.selectedIndex + delta)
    }

    func close() {
        if let parent = attachedParent {
            parent.removeChildWindow(panel)
            attachedParent = nil
        }
        if panel.isVisible {
            panel.orderOut(nil)
        }
    }
}

/// SQL/Redis editor: shared-core highlighting, the statement Command+Enter
/// would run outlined, and schema-aware completion as you type.
final class SQLTextView: NSTextView {
    var engine = Engine.postgres
    var profileID: String?
    var onRun: (() -> Void)?
    var onChange: (() -> Void)?
    var onActiveStatementUpdated: (() -> Void)?
    private(set) var activeRange: NSRange?
    private let completionPopup = CompletionPopup()
    private var activeCompletion: Helpers.CompletionResult?
    private var isApplyingCompletion = false
    private var textChangedInKeyDown = false
    private var completionWired = false
    private var lastCurrentLineRect: NSRect?
    private var editVersion: UInt64 = 0
    private var cachedTargetKey: (engine: Engine, editVersion: UInt64, selection: NSRange)?
    private var cachedTarget: Helpers.Target?
    private var highlightWorkItem: DispatchWorkItem?
    private var targetWorkItem: DispatchWorkItem?
    private var highlightGeneration: UInt64 = 0
    private var targetGeneration: UInt64 = 0
    private let generationLock = NSLock()
    private var latestHighlightGeneration: UInt64 = 0
    private var latestTargetGeneration: UInt64 = 0
    private static let analysisQueue = DispatchQueue(label: "dbm.native.sql.analysis", qos: .userInitiated)
    private static let asyncThreshold = 4096
    private static let currentLineFill = NSColor(white: 1, alpha: 0.025)
    private static let activeBandFill = Graphite.accent.withAlphaComponent(0.05)
    private static let activeBandRule = Graphite.accent.withAlphaComponent(0.2)
    private static let activeBandEdge = Graphite.accent.withAlphaComponent(0.5)

    private var rawNSString: NSString {
        textStorage?.mutableString ?? (string as NSString)
    }

    func bumpEditVersion() {
        editVersion &+= 1
    }

    override func didChangeText() {
        editVersion &+= 1
        textChangedInKeyDown = true
        super.didChangeText()
    }

    override func keyDown(with event: NSEvent) {
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        if flags.contains(.command), event.keyCode == 36 || event.keyCode == 76 {
            dismissCompletion()
            onRun?()
            return
        }
        if flags == .control, event.charactersIgnoringModifiers == " " {
            updateCompletion(explicit: true)
            return
        }
        if completionPopup.isOpen {
            if event.keyCode == 53 { // Escape
                dismissCompletion()
                return
            }
            if event.keyCode == 125 { // Down Arrow
                completionPopup.moveSelection(by: 1)
                return
            }
            if event.keyCode == 126 { // Up Arrow
                completionPopup.moveSelection(by: -1)
                return
            }
            if (event.keyCode == 36 || event.keyCode == 76 || event.keyCode == 48),
               flags.isDisjoint(with: [.command, .control, .option]) {
                acceptCompletion(at: completionPopup.selectedIndex)
                return
            }
        }
        textChangedInKeyDown = false
        super.keyDown(with: event)
        if textChangedInKeyDown {
            if flags.isDisjoint(with: [.command, .control]) {
                updateCompletion(explicit: false)
            } else {
                dismissCompletion()
            }
        } else {
            dismissCompletion()
        }
    }

    override func mouseDown(with event: NSEvent) {
        dismissCompletion()
        super.mouseDown(with: event)
    }

    override func resignFirstResponder() -> Bool {
        dismissCompletion()
        return super.resignFirstResponder()
    }

    override func viewWillMove(toWindow newWindow: NSWindow?) {
        if newWindow == nil {
            dismissCompletion()
        }
        super.viewWillMove(toWindow: newWindow)
    }

    func dismissCompletion() {
        activeCompletion = nil
        completionPopup.close()
    }

    private func updateCompletion(explicit: Bool) {
        guard !isApplyingCompletion, let window else {
            dismissCompletion()
            return
        }
        if !completionWired {
            completionWired = true
            completionPopup.onPick = { [weak self] index in
                self?.acceptCompletion(at: index)
            }
        }
        let selection = selectedRange()
        guard selection.length == 0 else {
            dismissCompletion()
            return
        }
        guard let result = Helpers.completeSql(
            profileID: profileID,
            engine: engine,
            text: string,
            cursor: selection.location,
            explicit: explicit
        ) else {
            dismissCompletion()
            return
        }
        activeCompletion = result
        let caretRect = caretScreenRect(at: selection.location, in: window)
        completionPopup.show(items: result.items, caretScreenRect: caretRect, parent: window)
    }

    private func caretScreenRect(at location: Int, in window: NSWindow) -> NSRect {
        let clamped = min(max(0, location), rawNSString.length)
        let rect = firstRect(forCharacterRange: NSRange(location: clamped, length: 0), actualRange: nil)
        if rect != .zero {
            return rect
        }
        if let line = currentLineRect {
            let inWindow = convert(NSRect(x: textContainerOrigin.x, y: line.minY, width: 1, height: line.height), to: nil)
            return window.convertToScreen(inWindow)
        }
        let fallback = convert(NSRect(x: textContainerOrigin.x, y: textContainerOrigin.y, width: 1, height: 18), to: nil)
        return window.convertToScreen(fallback)
    }

    private func acceptCompletion(at index: Int) {
        guard let result = activeCompletion, result.items.indices.contains(index) else {
            dismissCompletion()
            return
        }
        let item = result.items[index]
        let replaceRange = result.replaceRange
        dismissCompletion()
        guard replaceRange.location != NSNotFound,
              NSMaxRange(replaceRange) <= rawNSString.length else { return }
        isApplyingCompletion = true
        defer { isApplyingCompletion = false }
        if shouldChangeText(in: replaceRange, replacementString: item.insertText) {
            replaceCharacters(in: replaceRange, with: item.insertText)
            didChangeText()
            let newCursor = replaceRange.location + (item.insertText as NSString).length
            setSelectedRange(NSRange(location: newCursor, length: 0))
        }
    }

    // MARK: Bracket and quote pairing (CodeMirror's closeBrackets)

    private static let pairs: [String: String] = ["(": ")", "[": "]", "{": "}", "'": "'", "\"": "\"", "`": "`"]
    private static let closers: Set<String> = [")", "]", "}", "'", "\"", "`"]

    override func insertText(_ insertString: Any, replacementRange: NSRange) {
        guard let typed = insertString as? String, typed.count == 1, replacementRange.location == NSNotFound else {
            super.insertText(insertString, replacementRange: replacementRange)
            return
        }
        let text = rawNSString
        let selection = selectedRange()
        let end = NSMaxRange(selection)
        let next = end < text.length ? text.substring(with: NSRange(location: end, length: 1)) : ""
        // Type over a closer that is already there.
        if selection.length == 0, Self.closers.contains(typed), next == typed {
            setSelectedRange(NSRange(location: end + 1, length: 0))
            return
        }
        if let closer = Self.pairs[typed] {
            if selection.length > 0 {
                let inner = text.substring(with: selection)
                super.insertText(typed + inner + closer, replacementRange: selection)
                setSelectedRange(NSRange(location: selection.location + 1, length: selection.length))
                return
            }
            let previous = selection.location > 0 ? text.substring(with: NSRange(location: selection.location - 1, length: 1)) : ""
            let beforeWord = previous.first.map { $0.isLetter || $0.isNumber || $0 == "_" } ?? false
            let nextFree = next.isEmpty || next.rangeOfCharacter(from: .whitespacesAndNewlines) != nil || ")]},;".contains(next)
            if nextFree && !(typed == closer && beforeWord) {
                super.insertText(typed + closer, replacementRange: replacementRange)
                setSelectedRange(NSRange(location: selection.location + 1, length: 0))
                return
            }
        }
        super.insertText(insertString, replacementRange: replacementRange)
    }

    /// Backspace inside an empty pair removes both halves.
    override func deleteBackward(_ sender: Any?) {
        let selection = selectedRange()
        let text = rawNSString
        if selection.length == 0, selection.location > 0, selection.location < text.length {
            let previous = text.substring(with: NSRange(location: selection.location - 1, length: 1))
            let next = text.substring(with: NSRange(location: selection.location, length: 1))
            let pair = NSRange(location: selection.location - 1, length: 2)
            if Self.pairs[previous] == next, shouldChangeText(in: pair, replacementString: "") {
                replaceCharacters(in: pair, with: "")
                didChangeText()
                return
            }
        }
        super.deleteBackward(sender)
    }

    /// Command+/ toggles `-- ` line comments on the selected lines.
    @objc func toggleComment(_ sender: Any?) {
        guard engine != .redis else { return }
        let text = rawNSString
        let selection = selectedRange()
        let lines = text.lineRange(for: selection)
        let block = text.substring(with: lines)
        let trailingNewline = block.hasSuffix("\n")
        var parts = block.components(separatedBy: "\n")
        if trailingNewline { parts.removeLast() }
        let content = parts.filter { !$0.trimmingCharacters(in: .whitespaces).isEmpty }
        guard !content.isEmpty else { return }
        let commented = content.allSatisfy { $0.trimmingCharacters(in: .whitespaces).hasPrefix("--") }
        let indent = content.map { line in line.prefix { $0 == " " || $0 == "\t" }.count }.min() ?? 0
        let updated = parts.map { line -> String in
            if line.trimmingCharacters(in: .whitespaces).isEmpty { return line }
            if commented {
                guard let marker = line.range(of: "--") else { return line }
                var rest = line[marker.upperBound...]
                if rest.hasPrefix(" ") { rest = rest.dropFirst() }
                return String(line[..<marker.lowerBound]) + rest
            }
            let index = line.index(line.startIndex, offsetBy: indent)
            return String(line[..<index]) + "-- " + line[index...]
        }
        let replacement = updated.joined(separator: "\n") + (trailingNewline ? "\n" : "")
        guard shouldChangeText(in: lines, replacementString: replacement) else { return }
        replaceCharacters(in: lines, with: replacement)
        didChangeText()
        if selection.length == 0 {
            let shift = (updated[0] as NSString).length - (parts[0] as NSString).length
            setSelectedRange(NSRange(location: max(lines.location, selection.location + shift), length: 0))
        } else {
            setSelectedRange(NSRange(location: lines.location, length: (replacement as NSString).length - (trailingNewline ? 1 : 0)))
        }
    }

    override func setSelectedRanges(_ ranges: [NSValue], affinity: NSSelectionAffinity, stillSelecting: Bool) {
        super.setSelectedRanges(ranges, affinity: affinity, stillSelecting: stillSelecting)
        // Only repaint the current-line band and ruler when the caret moved to a different line.
        let nextLine = currentLineRect
        if nextLine != lastCurrentLineRect {
            if let prev = lastCurrentLineRect { setNeedsDisplay(prev) }
            if let nextLine { setNeedsDisplay(nextLine) }
            lastCurrentLineRect = nextLine
            enclosingScrollView?.verticalRulerView?.needsDisplay = true
        }
    }

    /// The line holding the insertion point, in view coordinates.
    var currentLineRect: NSRect? {
        guard let layoutManager else { return nil }
        let text = rawNSString
        let location = min(selectedRange().location, text.length)
        let origin = textContainerOrigin
        if location == text.length, text.length == 0 || text.character(at: text.length - 1) == 0x0a {
            let extra = layoutManager.extraLineFragmentRect
            guard !extra.isEmpty else { return nil }
            return NSRect(x: 0, y: extra.minY + origin.y, width: bounds.width, height: extra.height)
        }
        let glyph = layoutManager.glyphIndexForCharacter(at: min(location, max(0, text.length - 1)))
        let line = layoutManager.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil)
        return NSRect(x: 0, y: line.minY + origin.y, width: bounds.width, height: line.height)
    }

    func scheduleRehighlight() {
        highlightWorkItem?.cancel()
        highlightWorkItem = nil
        if (textStorage?.length ?? 0) <= Self.asyncThreshold {
            rehighlight()
            return
        }
        let item = DispatchWorkItem { [weak self] in
            self?.highlightWorkItem = nil
            self?.rehighlight()
        }
        highlightWorkItem = item
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.06, execute: item)
    }

    func rehighlight() {
        highlightWorkItem?.cancel()
        highlightWorkItem = nil
        guard let storage = textStorage, let layoutManager else { return }
        highlightGeneration &+= 1
        let generation = highlightGeneration
        generationLock.lock()
        latestHighlightGeneration = generation
        generationLock.unlock()
        let currentEngine = engine
        let text = string
        let length = storage.length
        if length <= Self.asyncThreshold {
            applyHighlight(Helpers.highlight(engine: currentEngine, text: text), to: layoutManager, length: length)
            return
        }
        Self.analysisQueue.async { [weak self] in
            guard let self else { return }
            self.generationLock.lock()
            let current = self.latestHighlightGeneration
            self.generationLock.unlock()
            guard current == generation else { return }
            let tokens = Helpers.highlight(engine: currentEngine, text: text)
            DispatchQueue.main.async { [weak self] in
                guard let self, self.highlightGeneration == generation,
                      let storage = self.textStorage, let layoutManager = self.layoutManager else { return }
                self.applyHighlight(tokens, to: layoutManager, length: storage.length)
            }
        }
    }

    private func applyHighlight(_ tokens: [(NSRange, String)], to layoutManager: NSLayoutManager, length: Int) {
        let full = NSRange(location: 0, length: length)
        layoutManager.removeTemporaryAttribute(.foregroundColor, forCharacterRange: full)
        for (range, kind) in tokens where range.location >= 0 && NSMaxRange(range) <= length {
            let color: NSColor
            switch kind {
            case "keyword": color = Graphite.keyword
            case "string": color = Graphite.string
            case "number": color = Graphite.number
            case "comment": color = Graphite.faint
            default: color = Graphite.accentText
            }
            layoutManager.addTemporaryAttribute(.foregroundColor, value: color, forCharacterRange: range)
        }
        typingAttributes = [.font: Graphite.mono(12.5), .foregroundColor: Graphite.text]
    }

    /// Recomputes the outlined statement; returns the current run target.
    /// Large documents analyze asynchronously unless `synchronous` is true.
    @discardableResult
    func updateActiveStatement(synchronous: Bool = false) -> Helpers.Target? {
        let currentSelection = selectedRange()
        let currentVersion = editVersion
        if let key = cachedTargetKey, key.engine == engine, key.editVersion == currentVersion, key.selection == currentSelection {
            applyActiveRange(from: cachedTarget)
            return cachedTarget
        }
        targetWorkItem?.cancel()
        targetWorkItem = nil
        targetGeneration &+= 1
        let generation = targetGeneration
        generationLock.lock()
        latestTargetGeneration = generation
        generationLock.unlock()
        let currentEngine = engine
        let length = textStorage?.length ?? (string as NSString).length
        if synchronous || length <= Self.asyncThreshold {
            let target = Helpers.executionTarget(engine: currentEngine, text: string, selection: currentSelection)
            cachedTargetKey = (currentEngine, currentVersion, currentSelection)
            cachedTarget = target
            applyActiveRange(from: target)
            return target
        }
        let work = DispatchWorkItem { [weak self] in
            guard let self, self.targetGeneration == generation else { return }
            self.targetWorkItem = nil
            let textSnapshot = self.string
            Self.analysisQueue.async { [weak self] in
                guard let self else { return }
                self.generationLock.lock()
                let current = self.latestTargetGeneration
                self.generationLock.unlock()
                guard current == generation else { return }
                let target = Helpers.executionTarget(engine: currentEngine, text: textSnapshot, selection: currentSelection)
                DispatchQueue.main.async { [weak self] in
                    guard let self, self.targetGeneration == generation else { return }
                    self.cachedTargetKey = (currentEngine, currentVersion, currentSelection)
                    self.cachedTarget = target
                    self.applyActiveRange(from: target)
                    self.onActiveStatementUpdated?()
                }
            }
        }
        targetWorkItem = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.04, execute: work)
        return cachedTarget
    }

    private func applyActiveRange(from target: Helpers.Target?) {
        let active = target.flatMap { $0.selection ? nil : $0.range }
        if active != activeRange {
            activeRange = active
            needsDisplay = true
        }
    }

    override func drawBackground(in rect: NSRect) {
        super.drawBackground(in: rect)
        // `.cm-activeLine`.
        if let line = currentLineRect, rect.intersects(line) {
            Self.currentLineFill.setFill()
            line.fill()
        }
        guard let activeRange, let layoutManager, let storage = textStorage,
              activeRange.location != NSNotFound, NSMaxRange(activeRange) <= storage.length else { return }
        let glyphs = layoutManager.glyphRange(forCharacterRange: activeRange, actualCharacterRange: nil)
        guard glyphs.length > 0 else { return }
        let first = layoutManager.lineFragmentRect(forGlyphAt: glyphs.location, effectiveRange: nil)
        let last = layoutManager.lineFragmentRect(forGlyphAt: NSMaxRange(glyphs) - 1, effectiveRange: nil)
        let union = first.union(last)
        let origin = textContainerOrigin
        let band = NSRect(x: 0, y: union.minY + origin.y, width: bounds.width, height: union.height)
        guard rect.intersects(band) else { return }
        // `.cm-active-sql-line`: a faint band, a left bar, and hairlines above
        // and below the statement.
        Self.activeBandFill.setFill()
        band.fill()
        Self.activeBandRule.setFill()
        NSRect(x: 0, y: band.minY, width: band.width, height: 1).fill()
        NSRect(x: 0, y: band.maxY - 1, width: band.width, height: 1).fill()
        Self.activeBandEdge.setFill()
        NSRect(x: 0, y: band.minY, width: 2, height: band.height).fill()
    }
}

/// Line numbers beside the editor.
final class LineNumberRuler: NSRulerView {
    private static let activeLineFill = NSColor(white: 1, alpha: 0.025)
    private static let lineNumberColor = NSColor(hex: 0x5c5c62)
    private static let lineNumberAttributes: [NSAttributedString.Key: Any] = [
        .font: Graphite.mono(11.5), .foregroundColor: lineNumberColor,
    ]
    private static let digitSize: NSSize = ("0" as NSString).size(withAttributes: lineNumberAttributes)

    private weak var editor: NSTextView?
    private var newlineOffsets: [Int] = []
    private var linesValid = false

    init(editor: NSTextView) {
        self.editor = editor
        super.init(scrollView: editor.enclosingScrollView, orientation: .verticalRuler)
        clientView = editor
        ruleThickness = 38
    }

    required init(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    func invalidateLineCache() {
        linesValid = false
        needsDisplay = true
    }

    private static func digitCount(_ number: Int) -> Int {
        if number < 10 { return 1 }
        if number < 100 { return 2 }
        if number < 1_000 { return 3 }
        if number < 10_000 { return 4 }
        if number < 100_000 { return 5 }
        return String(number).count
    }

    private func lineNumber(at utf16Location: Int, in text: NSString) -> Int {
        if !linesValid {
            newlineOffsets.removeAll(keepingCapacity: true)
            let len = text.length
            var pos = 0
            while pos < len {
                let found = text.range(of: "\n", options: .literal, range: NSRange(location: pos, length: len - pos))
                if found.location == NSNotFound { break }
                newlineOffsets.append(found.location)
                pos = found.location + 1
            }
            linesValid = true
        }
        var lo = 0, hi = newlineOffsets.count
        while lo < hi {
            let mid = (lo + hi) >> 1
            if newlineOffsets[mid] < utf16Location { lo = mid + 1 } else { hi = mid }
        }
        return lo + 1
    }

    override func drawHashMarksAndLabels(in rect: NSRect) {
        Graphite.bg.setFill()
        bounds.fill()
        Graphite.hairline.setFill()
        NSRect(x: bounds.maxX - 1, y: 0, width: 1, height: bounds.height).fill()
        guard let editor, let layoutManager = editor.layoutManager, let container = editor.textContainer else { return }
        // `.cm-activeLineGutter`.
        if let line = (editor as? SQLTextView)?.currentLineRect {
            let top = convert(NSPoint(x: 0, y: line.minY), from: editor).y
            Self.activeLineFill.setFill()
            NSRect(x: 0, y: top, width: bounds.width - 1, height: line.height).fill()
        }
        let text: NSString = editor.textStorage?.mutableString ?? (editor.string as NSString)
        let visible = editor.visibleRect
        let glyphs = layoutManager.glyphRange(forBoundingRect: visible, in: container)
        let characters = layoutManager.characterRange(forGlyphRange: glyphs, actualGlyphRange: nil)
        var line = lineNumber(at: characters.location, in: text)
        let yOffset = convert(NSPoint.zero, from: editor).y
        var index = characters.location
        func draw(_ number: Int, _ lineRect: NSRect) {
            let label = String(number) as NSString
            let width = CGFloat(Self.digitCount(number)) * Self.digitSize.width
            let y = yOffset + lineRect.minY + editor.textContainerOrigin.y + (lineRect.height - Self.digitSize.height) / 2
            label.draw(at: NSPoint(x: ruleThickness - width - 8, y: y), withAttributes: Self.lineNumberAttributes)
        }
        while index < NSMaxRange(characters) {
            let lineRange = text.lineRange(for: NSRange(location: index, length: 0))
            let glyph = layoutManager.glyphIndexForCharacter(at: lineRange.location)
            draw(line, layoutManager.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil))
            line += 1
            index = NSMaxRange(lineRange)
        }
        if text.length == 0 || (text.character(at: text.length - 1) == 0x0a && NSMaxRange(characters) >= text.length) {
            draw(line, layoutManager.extraLineFragmentRect.isEmpty
                 ? NSRect(x: 0, y: 0, width: 0, height: 17) : layoutManager.extraLineFragmentRect)
        }
    }
}

final class HistoryRow: NSView {
    private let sql: String
    private let preview: NSString
    private let timeLabel: NSString
    private let success: Bool
    private let onPick: (String) -> Void
    private var hovering = false

    init(entry: [String: Any], onPick: @escaping (String) -> Void) {
        let sql = string(entry["sql"])
        self.sql = sql
        self.success = bool(entry["success"])
        let previewText = String(sql.prefix(400)).split(whereSeparator: \.isWhitespace).joined(separator: " ")
        self.preview = previewText as NSString
        let raw = string(entry["executedAt"])
        let date = HistoryRow.executedAtFractional.date(from: raw) ?? HistoryRow.executedAtPlain.date(from: raw)
        self.timeLabel = (date.map { HistoryRow.timeFormat.string(from: $0) } ?? "") as NSString
        self.onPick = onPick
        super.init(frame: .zero)
        translatesAutoresizingMaskIntoConstraints = false
        heightAnchor.constraint(equalToConstant: 50).isActive = true
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseEnteredAndExited, .activeInActiveApp, .inVisibleRect], owner: self, userInfo: nil))
        toolTip = "\(int(entry["durationMs"])) ms\n\n\(String(sql.prefix(2000)))"
        setAccessibilityElement(true)
        setAccessibilityRole(.button)
        setAccessibilityLabel(sql)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    override var isFlipped: Bool { true }
    override func resetCursorRects() { addCursorRect(bounds, cursor: .pointingHand) }
    override func mouseEntered(with event: NSEvent) { hovering = true; needsDisplay = true }
    override func mouseExited(with event: NSEvent) { hovering = false; needsDisplay = true }
    override func mouseDown(with event: NSEvent) {}
    override func mouseUp(with event: NSEvent) {
        guard bounds.contains(convert(event.locationInWindow, from: nil)) else { return }
        onPick(sql)
    }
    override func accessibilityPerformPress() -> Bool { onPick(sql); return true }

    static let timeFormat: DateFormatter = {
        let formatter = DateFormatter()
        formatter.timeStyle = .medium
        formatter.dateStyle = .none
        return formatter
    }()

    // Shared: formatters are costly to create, and rows redraw often.
    private static let executedAtFractional: ISO8601DateFormatter = {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return formatter
    }()
    private static let executedAtPlain = ISO8601DateFormatter()

    override func draw(_ dirtyRect: NSRect) {
        if hovering { Graphite.hoverWash.setFill(); NSBezierPath(roundedRect: bounds, xRadius: 6, yRadius: 6).fill() }
        (success ? Icon.check : Icon.alert).draw(in: NSRect(x: 14, y: 11, width: 12, height: 12),
                                                 color: success ? Graphite.success : Graphite.danger)
        preview.draw(with: NSRect(x: 34, y: 9, width: bounds.width - 44, height: 16),
                     options: [.usesLineFragmentOrigin, .truncatesLastVisibleLine],
                     attributes: [.font: Graphite.mono(12), .foregroundColor: hovering ? Graphite.text : Graphite.secondary, .paragraphStyle: Graphite.truncateLeft])
        timeLabel.draw(at: NSPoint(x: 34, y: 29), withAttributes: [.font: Graphite.ui(11), .foregroundColor: Graphite.faint])
    }
}

/// A visible, full-width drag target, separate from the editor and table borders.
final class QuerySplitView: NSSplitView {
    override var dividerThickness: CGFloat { 12 }

    override func drawDivider(in rect: NSRect) {
        Graphite.bg.setFill()
        rect.fill()
        Graphite.border.setFill()
        NSRect(x: rect.minX + 14, y: rect.midY, width: max(0, rect.width - 28), height: 1).fill()
        Graphite.faint.setFill()
        NSBezierPath(roundedRect: NSRect(x: rect.midX - 18, y: rect.midY - 1, width: 36, height: 3),
                     xRadius: 1.5, yRadius: 1.5).fill()
    }
}

final class QueryPane: NSView, NSTextViewDelegate, NSSplitViewDelegate {
    private weak var host: QueryHost?
    let tab: WorkTab
    private let titleLabel = label("", font: Graphite.ui(15, .semibold), color: Graphite.textStrong)
    private let queryStatus = label("", font: Graphite.ui(11.5), color: Graphite.muted)
    private lazy var refreshButton = GButton("Refresh", icon: .refresh, style: .secondary) { [weak self] in self?.refreshResult() }
    private lazy var runButton = GButton("Run statement", icon: .play, style: .primary, shortcut: "⌘↵") { [weak self] in self?.runFromEditor() }
    let editor = SQLTextView()
    private let editorScroll = NSScrollView()
    private let hint = label("", font: Graphite.ui(11), color: Graphite.faint)
    // `.editor-selection-run`: floats over the editor while text is selected.
    private lazy var selectionRunButton = GButton("Run selection", icon: .play, style: .primary) { [weak self] in self?.runFromEditor() }
    private let historyCount = label("0", font: Graphite.ui(11), color: Graphite.faint)
    private let historyList = vstack([], spacing: 0)
    private let historyEmpty = label("Run a query to start history.", font: Graphite.ui(12.5), color: Graphite.faint)
    private var historySignature = ""
    private let results = FlippedView()
    private let resultBody = FlippedView()
    private let resultGrid = ResultGrid()
    private let resultCard = PanelView(fill: Graphite.bg)
    private lazy var copyButton = GButton("Copy results", icon: .copy, style: .toolbar,
        tooltip: "Copy results as CSV with headers") { [weak self] in self?.copyVisible() }
    private lazy var exportButton = GButton("Save CSV", icon: .download, style: .toolbar,
        tooltip: "Save the displayed query results to a CSV file") { [weak self] in
        guard let self else { return }
        self.host?.exportQueryResult(self.tab)
    }
    private let exportHint = label("", font: Graphite.ui(11.5), color: Graphite.modified)
    private lazy var resultActions = hstack([copyButton, exportButton, exportHint, spacer()], spacing: 8)
    private let errorView = MessageView()
    // Optional: the editor's selection delegate reloads before `build()` ends.
    private var bodyBelowTop: NSLayoutConstraint?
    private var bodyBelowError: NSLayoutConstraint?
    // `.query-empty` / `.empty-state`: faint 12.5 pt, centred.
    private let placeholder = label("Results will appear here.", font: Graphite.ui(12.5), color: Graphite.faint)
    private(set) var embeddedPane: TablePane?
    private var shownResult: UUID?
    private let split = QuerySplitView()

    init(tab: WorkTab, host: QueryHost) {
        self.tab = tab
        self.host = host
        super.init(frame: .zero)
        translatesAutoresizingMaskIntoConstraints = false
        build()
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    override var isFlipped: Bool { true }

    private func build() {
        let engine = host?.engine(of: tab) ?? .postgres
        let toolbar = FlippedView()
        toolbar.translatesAutoresizingMaskIntoConstraints = false
        titleLabel.setContentCompressionResistancePriority(.defaultHigh, for: .horizontal)
        queryStatus.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        toolbar.pin(hstack([titleLabel, queryStatus, spacer(), refreshButton, runButton], spacing: 8),
                    insets: NSEdgeInsets(top: 7, left: 14, bottom: 7, right: 14))
        refreshButton.minHeight = 30
        runButton.minHeight = 30

        editor.engine = engine
        editor.profileID = tab.profileID
        editor.delegate = self
        editor.isRichText = false
        editor.allowsUndo = true
        editor.isAutomaticQuoteSubstitutionEnabled = false
        editor.isAutomaticDashSubstitutionEnabled = false
        editor.isAutomaticTextReplacementEnabled = false
        editor.isAutomaticSpellingCorrectionEnabled = false
        editor.isContinuousSpellCheckingEnabled = false
        editor.smartInsertDeleteEnabled = false
        editor.usesFindBar = true
        editor.isIncrementalSearchingEnabled = true
        editor.drawsBackground = true
        editor.backgroundColor = Graphite.bg
        editor.insertionPointColor = Graphite.accent
        editor.selectedTextAttributes = [.backgroundColor: Graphite.accent.withAlphaComponent(0.28)]
        editor.textContainerInset = NSSize(width: 6, height: 8)
        editor.isVerticallyResizable = true
        editor.isHorizontallyResizable = true
        editor.autoresizingMask = [.width]
        editor.textContainer?.widthTracksTextView = false
        editor.textContainer?.containerSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        editor.maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        editor.font = Graphite.mono(12.5)
        editor.textColor = Graphite.text
        editor.string = tab.sql
        editor.setAccessibilityLabel(engine == .redis ? "Redis command editor" : "SQL editor")
        editor.onRun = { [weak self] in self?.runFromEditor() }
        editor.onActiveStatementUpdated = { [weak self] in self?.updateEditorActions() }
        editorScroll.translatesAutoresizingMaskIntoConstraints = false
        editorScroll.documentView = editor
        editorScroll.hasVerticalScroller = true
        editorScroll.hasHorizontalScroller = true
        editorScroll.autohidesScrollers = true
        editorScroll.scrollerStyle = .overlay
        editorScroll.drawsBackground = true
        editorScroll.backgroundColor = Graphite.bg
        let ruler = LineNumberRuler(editor: editor)
        editorScroll.verticalRulerView = ruler
        editorScroll.hasVerticalRuler = true
        editorScroll.rulersVisible = true
        editor.rehighlight()
        editor.setSelectedRange(tab.selection)
        editor.updateActiveStatement()

        if engine == .redis { historyEmpty.stringValue = "Run a command to start history." }
        hint.stringValue = engine == .redis
            ? "Command+Enter runs the outlined command or selection. Results show up to 10,000 rows."
            : "Command+Enter runs the outlined statement or selection. Results show up to 10,000 rows."
        let editorCard = PanelView(fill: Graphite.bg)
        editorCard.radius = 10
        editorCard.outline = Graphite.border
        let hintBar = PanelView(fill: nil, edges: [.top])
        hintBar.edgeColor = Graphite.hairline
        hintBar.pin(hint, insets: NSEdgeInsets(top: 6, left: 10, bottom: 6, right: 10))
        let editorColumn = vstack([editorScroll, hintBar], spacing: 0)
        editorColumn.distribution = .fill
        editorScroll.widthAnchor.constraint(equalTo: editorColumn.widthAnchor).isActive = true
        hintBar.widthAnchor.constraint(equalTo: editorColumn.widthAnchor).isActive = true
        editorScroll.setContentHuggingPriority(.init(1), for: .vertical)
        editorCard.pin(editorColumn, insets: NSEdgeInsets(top: 1, left: 1, bottom: 1, right: 1))
        selectionRunButton.minHeight = 26
        selectionRunButton.labelFont = Graphite.ui(12, .semibold)
        selectionRunButton.toolTip = engine == .redis
            ? "Run the selected command (Command+Enter)" : "Run the selected SQL (Command+Enter)"
        let lift = NSShadow()
        lift.shadowColor = NSColor(white: 0, alpha: 0.35)
        lift.shadowOffset = NSSize(width: 0, height: -6)
        lift.shadowBlurRadius = 18
        selectionRunButton.shadow = lift
        selectionRunButton.isHidden = true
        editorCard.addSubview(selectionRunButton)
        NSLayoutConstraint.activate([
            selectionRunButton.topAnchor.constraint(equalTo: editorCard.topAnchor, constant: 9),
            selectionRunButton.trailingAnchor.constraint(equalTo: editorCard.trailingAnchor, constant: -11),
        ])

        let historyCard = PanelView(fill: Graphite.chrome)
        historyCard.radius = 10
        historyCard.outline = Graphite.border
        let historyHeader = PanelView(fill: nil, edges: [.bottom])
        historyHeader.pin(hstack([label("History", font: Graphite.ui(13, .semibold), color: Graphite.textStrong), spacer(), historyCount]),
                          insets: NSEdgeInsets(top: 10, left: 12, bottom: 10, right: 12))
        let historyScroll = verticalScroll(historyList)
        let historyColumn = vstack([historyHeader, historyScroll], spacing: 0)
        historyColumn.distribution = .fill
        historyHeader.widthAnchor.constraint(equalTo: historyColumn.widthAnchor).isActive = true
        historyScroll.widthAnchor.constraint(equalTo: historyColumn.widthAnchor).isActive = true
        historyScroll.setContentHuggingPriority(.init(1), for: .vertical)
        historyCard.pin(historyColumn, insets: NSEdgeInsets(top: 1, left: 1, bottom: 1, right: 1))
        historyCard.addSubview(historyEmpty)
        // Wraps inside the 250 pt card instead of running past its edge.
        historyEmpty.lineBreakMode = .byWordWrapping
        historyEmpty.maximumNumberOfLines = 0
        historyEmpty.preferredMaxLayoutWidth = 250 - 24
        NSLayoutConstraint.activate([
            historyEmpty.leadingAnchor.constraint(equalTo: historyCard.leadingAnchor, constant: 12),
            historyEmpty.trailingAnchor.constraint(lessThanOrEqualTo: historyCard.trailingAnchor, constant: -12),
            historyEmpty.topAnchor.constraint(equalTo: historyCard.topAnchor, constant: 52),
            historyCard.widthAnchor.constraint(equalToConstant: 250),
        ])

        let top = FlippedView()
        top.translatesAutoresizingMaskIntoConstraints = false
        let row = hstack([editorCard, historyCard], spacing: 10)
        row.distribution = .fill
        top.pin(row, insets: NSEdgeInsets(top: 2, left: 14, bottom: 0, right: 14))
        editorCard.heightAnchor.constraint(equalTo: row.heightAnchor).isActive = true
        historyCard.heightAnchor.constraint(equalTo: row.heightAnchor).isActive = true
        editorCard.setContentHuggingPriority(.init(1), for: .horizontal)

        resultCard.radius = 10
        resultCard.outline = Graphite.border
        resultGrid.onCopyValue = { [weak self] in self?.host?.showToast("Copied value.", success: true) }
        resultGrid.onCopyRows = { [weak self] count in
            self?.host?.showToast("Copied \(formatCount(count)) result \(count == 1 ? "row" : "rows") as CSV.", success: true)
        }
        let resultColumn = vstack([resultActions, resultGrid.scroll], spacing: 0)
        resultColumn.distribution = .fill
        resultActions.widthAnchor.constraint(equalTo: resultColumn.widthAnchor).isActive = true
        resultGrid.scroll.widthAnchor.constraint(equalTo: resultColumn.widthAnchor).isActive = true
        resultGrid.scroll.setContentHuggingPriority(.init(1), for: .vertical)
        resultCard.pin(resultColumn, insets: NSEdgeInsets(top: 1, left: 1, bottom: 1, right: 1))
        exportHint.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        results.translatesAutoresizingMaskIntoConstraints = false
        resultBody.translatesAutoresizingMaskIntoConstraints = false
        results.addSubview(resultBody)
        resultBody.pin(resultCard, insets: NSEdgeInsets(top: 8, left: 14, bottom: 12, right: 14))
        resultBody.addSubview(placeholder)
        results.addSubview(errorView)
        bodyBelowTop = resultBody.topAnchor.constraint(equalTo: results.topAnchor)
        bodyBelowError = resultBody.topAnchor.constraint(equalTo: errorView.bottomAnchor, constant: 8)
        errorView.onDismiss = { [weak self] in
            self?.tab.queryError = nil
            self?.layoutError()
        }
        errorView.onOpen = { [weak self] url in self?.host?.revealExport(url, open: true) }
        errorView.onReveal = { [weak self] url in self?.host?.revealExport(url, open: false) }
        NSLayoutConstraint.activate([
            errorView.topAnchor.constraint(equalTo: results.topAnchor, constant: 8),
            errorView.leadingAnchor.constraint(equalTo: results.leadingAnchor, constant: 14),
            errorView.trailingAnchor.constraint(equalTo: results.trailingAnchor, constant: -14),
            bodyBelowTop!,
            resultBody.leadingAnchor.constraint(equalTo: results.leadingAnchor),
            resultBody.trailingAnchor.constraint(equalTo: results.trailingAnchor),
            resultBody.bottomAnchor.constraint(equalTo: results.bottomAnchor),
            placeholder.centerXAnchor.constraint(equalTo: resultBody.centerXAnchor),
            placeholder.centerYAnchor.constraint(equalTo: resultBody.centerYAnchor),
        ])

        split.isVertical = false
        split.dividerStyle = .thin
        split.delegate = self
        split.translatesAutoresizingMaskIntoConstraints = false
        split.addArrangedSubview(top)
        split.addArrangedSubview(results)
        split.setHoldingPriority(.init(260), forSubviewAt: 0)
        split.setHoldingPriority(.init(250), forSubviewAt: 1)

        addSubview(toolbar)
        addSubview(split)
        NSLayoutConstraint.activate([
            toolbar.topAnchor.constraint(equalTo: topAnchor),
            toolbar.leadingAnchor.constraint(equalTo: leadingAnchor),
            toolbar.trailingAnchor.constraint(equalTo: trailingAnchor),
            toolbar.heightAnchor.constraint(equalToConstant: Graphite.toolbarHeight),
            split.topAnchor.constraint(equalTo: toolbar.bottomAnchor),
            split.leadingAnchor.constraint(equalTo: leadingAnchor),
            split.trailingAnchor.constraint(equalTo: trailingAnchor),
            split.bottomAnchor.constraint(equalTo: bottomAnchor),
            top.heightAnchor.constraint(greaterThanOrEqualToConstant: 150),
            results.heightAnchor.constraint(greaterThanOrEqualToConstant: 120),
        ])
        reload()
    }

    private var positioned = false

    override func layout() {
        super.layout()
        if !positioned, split.bounds.height > 0 {
            positioned = true
            split.setPosition(min(300, split.bounds.height * 0.45), ofDividerAt: 0)
        }
    }

    func splitView(_ splitView: NSSplitView, constrainMinCoordinate proposedMinimumPosition: CGFloat, ofSubviewAt dividerIndex: Int) -> CGFloat { 150 }
    func splitView(_ splitView: NSSplitView, constrainMaxCoordinate proposedMaximumPosition: CGFloat, ofSubviewAt dividerIndex: Int) -> CGFloat {
        splitView.bounds.height - splitView.dividerThickness - 120
    }

    func splitView(_ splitView: NSSplitView, effectiveRect proposedEffectiveRect: NSRect,
                   forDrawnRect drawnRect: NSRect, ofDividerAt dividerIndex: Int) -> NSRect {
        drawnRect.insetBy(dx: 0, dy: -2).intersection(splitView.bounds)
    }

    // MARK: State → views

    private func updateEditorActions() {
        let running = host?.isRunning(tab)
        let target = editor.updateActiveStatement()
        let engine = host?.engine(of: tab) ?? .postgres
        let exporting = host?.isExporting(tab) ?? false
        let nextRunTitle = running == "run" ? "Running…"
            : target?.selection == true ? "Run selection" : engine == .redis ? "Run command" : "Run statement"
        // "Running…" keeps the idle label's width, so Refresh and the title
        // don't shift while a query runs.
        if running != "run" {
            runButton.minWidth = 0
        } else if runButton.title != nextRunTitle {
            runButton.minWidth = runButton.intrinsicContentSize.width
        }
        if runButton.title != nextRunTitle { runButton.title = nextRunTitle }
        runButton.isEnabled = running == nil && !exporting && target != nil
        selectionRunButton.isHidden = target?.selection != true
        selectionRunButton.isEnabled = running == nil && !exporting
    }

    func reload() {
        if titleLabel.stringValue != tab.title { titleLabel.stringValue = tab.title }
        let running = host?.isRunning(tab)
        let exporting = host?.isExporting(tab) ?? false
        updateEditorActions()
        let nextRefreshTitle = running == "refresh" ? "Refreshing…" : "Refresh"
        if refreshButton.title != nextRefreshTitle { refreshButton.title = nextRefreshTitle }
        refreshButton.isEnabled = running == nil && !exporting && tab.lastExecuted != nil && !(embeddedPane?.tab.dirty ?? false)
        refreshButton.toolTip = tab.lastExecuted != nil
            ? "Run the last statement again" : "Run a statement first to enable refresh"
        copyButton.isEnabled = running == nil && !exporting
        exportButton.isEnabled = running == nil && !exporting
        let nextExportTitle = exporting ? "Saving…" : "Save CSV"
        if exportButton.title != nextExportTitle { exportButton.title = nextExportTitle }
        reloadHistory()
        reloadResult()
    }

    private func reloadHistory() {
        let entries = host?.history(for: tab) ?? []
        historyCount.stringValue = String(entries.count)
        historyEmpty.isHidden = !entries.isEmpty
        let signature = entries.prefix(100).map { "\(string($0["id"]))" }.joined(separator: ",")
        guard signature != historySignature else { return }
        historySignature = signature
        historyList.arrangedSubviews.forEach { $0.removeFromSuperview() }
        for entry in entries.prefix(100) {
            let row = HistoryRow(entry: entry) { [weak self] sql in self?.load(sql: sql) }
            historyList.addArrangedSubview(row)
            row.widthAnchor.constraint(equalTo: historyList.widthAnchor).isActive = true
        }
    }

    private func layoutError() {
        let visible = !errorView.isHidden
        bodyBelowTop?.isActive = !visible
        bodyBelowError?.isActive = visible
    }

    private func reloadResult() {
        errorView.show(tab.queryError)
        defer { layoutError() }
        guard let result = tab.result else {
            if shownResult != nil || embeddedPane != nil || placeholder.isHidden || !resultCard.isHidden || !queryStatus.isHidden {
                resultGrid.show(columns: [], rows: [])
                [queryStatus, resultCard].forEach { $0.isHidden = true }
                embeddedPane?.removeFromSuperview()
                embeddedPane = nil
                placeholder.stringValue = "Results will appear here."
                placeholder.isHidden = false
                shownResult = nil
            }
            return
        }
        placeholder.isHidden = true
        queryStatus.isHidden = tab.queryError?.kind == .error || host?.isRunning(tab) != nil
        let duration = int(result["durationMs"])
        queryStatus.stringValue = "Query completed in \(duration) ms"
        queryStatus.toolTip = queryStatus.stringValue
        if let host, tab.embedded != nil || tab.tableState != nil {
            if shownResult != nil {
                resultGrid.show(columns: [], rows: [])
                shownResult = nil
            }
            resultCard.isHidden = true
            if embeddedPane == nil, tab.tableState != nil {
                let pane = TablePane(tab: tab, host: host, embedded: true)
                resultBody.pin(pane)
                embeddedPane = pane
            }
            embeddedPane?.reload()
            return
        }
        embeddedPane?.removeFromSuperview()
        embeddedPane = nil
        let columns = array(result["columns"])
        let rowCount = (result["rows"] as? NSArray)?.count ?? 0
        let affected = optionalInt(result["affectedRows"]).map { " · \($0) affected" } ?? ""
        // Server notices, such as the next SCAN cursor.
        let notices = (result["notices"] as? [String] ?? []).map { " · \($0)" }.joined()
        queryStatus.stringValue += " · \(int(result["rowCount"])) rows\(affected)\(notices)"
        queryStatus.toolTip = queryStatus.stringValue
        exportHint.stringValue = "Showing first \(rowCount.formatted()) rows."
        exportHint.isHidden = !bool(result["truncated"])
        resultCard.isHidden = columns.isEmpty
        if columns.isEmpty {
            placeholder.stringValue = "Statement completed without a result set."
            placeholder.isHidden = false
        }
        if shownResult != tab.resultID {
            shownResult = tab.resultID
            let rows = result["rows"] as? [[Any]] ?? []
            resultGrid.show(columns: columns, rows: rows)
        }
    }

    // MARK: Editing

    func textDidChange(_ notification: Notification) {
        tab.sql = editor.string
        (editorScroll.verticalRulerView as? LineNumberRuler)?.invalidateLineCache()
        editor.scheduleRehighlight()
        updateEditorActions()
    }

    func textViewDidChangeSelection(_ notification: Notification) {
        tab.selection = editor.selectedRange()
        updateEditorActions()
    }

    private func load(sql: String) {
        editor.dismissCompletion()
        editor.string = sql
        editor.bumpEditVersion()
        tab.sql = sql
        (editorScroll.verticalRulerView as? LineNumberRuler)?.invalidateLineCache()
        editor.rehighlight()
        editor.setSelectedRange(NSRange(location: (sql as NSString).length, length: 0))
        window?.makeFirstResponder(editor)
        updateEditorActions()
    }

    private func runFromEditor() {
        guard let target = editor.updateActiveStatement(synchronous: true) else { return }
        host?.runQuery(tab, sql: target.sql, refresh: false)
    }

    private func refreshResult() {
        guard let sql = tab.lastExecuted else { return }
        host?.runQuery(tab, sql: sql, refresh: true)
    }

    private func copyVisible() {
        guard let result = tab.result, tab.embedded == nil else { return }
        let columns = array(result["columns"]).map { string($0["name"]) }
        guard !columns.isEmpty else { return }
        let rows = result["rows"] as? [[Any]] ?? []
        let rowCount = rows.count
        let finishCopy: (String) -> Void = { [weak self] csv in
            guard let self else { return }
            self.host?.copyText(csv)
            self.copyButton.flashCopied()
            self.host?.showToast("Copied \(formatCount(rowCount)) result \(rowCount == 1 ? "row" : "rows") as CSV.", success: true)
        }
        if rowCount > 200 {
            DispatchQueue.global(qos: .userInitiated).async {
                let csv = Helpers.csv(columns: columns, rows: rows)
                DispatchQueue.main.async { finishCopy(csv) }
            }
        } else {
            finishCopy(Helpers.csv(columns: columns, rows: rows))
        }
    }
}
