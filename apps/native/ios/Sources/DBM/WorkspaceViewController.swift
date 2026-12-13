import UIKit

/// The workbench: a persistent source list at 700pt and wider, otherwise an
/// Explorer sheet; query and table tabs over one result grid.
@MainActor
final class WorkspaceViewController: UIViewController, UITextViewDelegate {
    let model: AppModel
    private var renderer: ModelRenderer?
    private var sidebar: SourceListView?
    private var rootRow: UIStackView!
    private let titleLabel = label(size: 13, bold: true), subtitle = label(size: 11, color: Graphite.faint)
    private let colorDot = dot(Graphite.accent)
    private var explorerButton: UIButton!
    private let tabs = hstack([], spacing: 1)
    private let queryBar = UIView(), tableBar = UIView()
    private let editorTitle = label(color: Graphite.secondary)
    private var refreshQuery: UIButton!, run: UIButton!
    private let tableIcon = UIImageView(), tableTitle = label()
    private let editor = UITextView()
    private let editorBox = UIView()
    private let grid = GridView()
    private let rowsLabel = label(size: 11, color: Graphite.muted)
    private let truncated = label("Results truncated at 1,000 rows", size: 11, color: Graphite.muted)
    private let pageLabel = label(size: 11)
    private var previousPage: UIButton!, nextPage: UIButton!
    private struct TabsSignature: Equatable { let redis: Bool; let showingTable: Bool; let selectedTable: String?; let colorHex: String }
    private struct TableBarSignature: Equatable { let redis: Bool; let schema: String; let table: String; let colorHex: String }
    private weak var explorer: UIViewController?
    private var shownActive: String?, shownShowingTable = false, wide = false
    private var shownColorHex: String?
    private var shownColor: UIColor = Graphite.accent
    private var shownGridID: UUID?
    private var shownTabs: TabsSignature?
    private var shownTableBar: TableBarSignature?
    private let explorerState = ExplorerState()

    init(model: AppModel) { self.model = model; super.init(nibName: nil, bundle: nil) }
    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        view.backgroundColor = Graphite.bg
        explorerButton = button(nil, image: "sidebar.left", size: 13) { [weak self] in self?.showExplorer() }
        explorerButton.accessibilityLabel = "Explorer"; explorerButton.accessibilityIdentifier = "explorer"; explorerButton.size(44, 44)
        let disconnect = button(nil, image: "rectangle.portrait.and.arrow.right", size: 13) { [weak self] in self?.model.disconnect() }
        disconnect.accessibilityLabel = "Disconnect"; disconnect.size(44, 44)
        let header = hstack([colorDot, vstack([titleLabel, subtitle], spacing: 1, alignment: .leading), spacer(), explorerButton, disconnect], spacing: 9)
            .padded(.init(top: 0, left: 12, bottom: 0, right: 12))
        header.backgroundColor = Graphite.chrome; header.size(nil, 48)

        let tabScroll = UIScrollView(); tabScroll.showsHorizontalScrollIndicator = false
        tabScroll.addSubview(tabs); tabs.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            tabs.leadingAnchor.constraint(equalTo: tabScroll.contentLayoutGuide.leadingAnchor, constant: 8),
            tabs.trailingAnchor.constraint(equalTo: tabScroll.contentLayoutGuide.trailingAnchor, constant: -8),
            tabs.topAnchor.constraint(equalTo: tabScroll.contentLayoutGuide.topAnchor),
            tabs.bottomAnchor.constraint(equalTo: tabScroll.contentLayoutGuide.bottomAnchor),
            tabs.heightAnchor.constraint(equalTo: tabScroll.frameLayoutGuide.heightAnchor),
        ])
        tabScroll.backgroundColor = Graphite.chrome; tabScroll.size(nil, 38); tabScroll.bottomBorder()

        refreshQuery = button("Refresh", image: "arrow.clockwise", style: .secondary, height: 36) { [weak self] in self?.model.refresh() }
        refreshQuery.accessibilityIdentifier = "refresh-query"
        run = button("Run", image: "play.fill", style: .primary, height: 36) { [weak self] in self?.model.run() }
        run.accessibilityIdentifier = "run-query"
        editorTitle.font = Graphite.font(12)
        editorTitle.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        bar(queryBar, [editorTitle, spacer(), refreshQuery, run], spacing: 6)
        let tableRefresh = button("Refresh", image: "arrow.clockwise", style: .secondary, height: 36) { [weak self] in self?.model.refresh() }
        tableIcon.contentMode = .center; tableIcon.setContentHuggingPriority(.required, for: .horizontal)
        bar(tableBar, [tableIcon, tableTitle, spacer(), tableRefresh], spacing: 8)

        editor.font = Graphite.font(12); editor.textColor = Graphite.text; editor.backgroundColor = Graphite.bg; editor.tintColor = Graphite.accent
        editor.autocorrectionType = .no; editor.autocapitalizationType = .none; editor.spellCheckingType = .no
        editor.smartQuotesType = .no; editor.smartDashesType = .no; editor.smartInsertDeleteType = .no
        editor.accessibilityIdentifier = "query-editor"; editor.delegate = self
        editorBox.backgroundColor = Graphite.bg
        editorBox.addSubview(editor); editor.pin(to: editorBox, insets: .init(top: 8, left: 8, bottom: 8, right: 8))
        let preferred = editor.heightAnchor.constraint(equalToConstant: 170); preferred.priority = .defaultHigh
        NSLayoutConstraint.activate([preferred, editor.heightAnchor.constraint(greaterThanOrEqualToConstant: 112)])

        truncated.accessibilityIdentifier = "query-truncated"
        previousPage = button(nil, image: "chevron.left") { [weak self] in self?.model.previous() }
        previousPage.accessibilityLabel = "Previous"; previousPage.size(36, 44)
        nextPage = button(nil, image: "chevron.right") { [weak self] in self?.model.next() }
        nextPage.accessibilityLabel = "Next"; nextPage.size(36, 44)
        let footer = hstack([rowsLabel, spacer(), truncated, previousPage, pageLabel, nextPage], spacing: 12).padded(.init(top: 0, left: 12, bottom: 0, right: 12))
        footer.backgroundColor = Graphite.chrome; footer.size(nil, 44); footer.topBorder()
        let gridMinimum = grid.heightAnchor.constraint(greaterThanOrEqualToConstant: 80); gridMinimum.priority = .init(800)
        gridMinimum.isActive = true

        let workbench = vstack([header, tabScroll, queryBar, editorBox, tableBar, grid, footer])
        let row = hstack([workbench], spacing: 0, alignment: .fill)
        rootRow = row
        let footerBackground = UIView(); footerBackground.backgroundColor = Graphite.chrome
        let topBackground = UIView(); topBackground.backgroundColor = Graphite.chrome
        for background in [footerBackground, topBackground] { view.addSubview(background); background.translatesAutoresizingMaskIntoConstraints = false }
        view.addSubview(row); row.translatesAutoresizingMaskIntoConstraints = false
        let guide = view.safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            row.topAnchor.constraint(equalTo: guide.topAnchor), row.bottomAnchor.constraint(equalTo: guide.bottomAnchor),
            row.leadingAnchor.constraint(equalTo: guide.leadingAnchor), row.trailingAnchor.constraint(equalTo: guide.trailingAnchor),
            footerBackground.topAnchor.constraint(equalTo: footer.topAnchor), footerBackground.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            footerBackground.leadingAnchor.constraint(equalTo: view.leadingAnchor), footerBackground.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            topBackground.topAnchor.constraint(equalTo: view.topAnchor), topBackground.bottomAnchor.constraint(equalTo: header.bottomAnchor),
            topBackground.leadingAnchor.constraint(equalTo: view.leadingAnchor), topBackground.trailingAnchor.constraint(equalTo: view.trailingAnchor),
        ])
        renderer = ModelRenderer(model) { [weak self] in self?.render() }
        render()
    }

    // Before layout, so the first pass already has the right columns.
    override func viewWillLayoutSubviews() {
        super.viewWillLayoutSubviews()
        let isWide = view.bounds.width >= 700
        guard isWide != wide else { return }
        wide = isWide; explorerButton.isHidden = isWide
        if isWide {
            if sidebar == nil {
                let list = SourceListView(model: model, state: explorerState, close: nil)
                list.size(250, nil)
                rootRow.insertArrangedSubview(list, at: 0)
                sidebar = list
            }
            sidebar?.isHidden = false
            explorer?.dismiss(animated: false)
        } else {
            sidebar?.isHidden = true
        }
    }

    func textViewDidChange(_ textView: UITextView) {
        model.sql = textView.text
        run.isEnabled = !textView.text.allSatisfy(\.isWhitespace)
    }

    private func bar(_ container: UIView, _ views: [UIView], spacing: CGFloat) {
        let stack = hstack(views, spacing: spacing)
        container.addSubview(stack); stack.pin(to: container, insets: .init(top: 0, left: 12, bottom: 0, right: 12))
        container.backgroundColor = Graphite.chrome; container.size(nil, 42); container.bottomBorder()
    }

    private func render() {
        explorerState.sync(profileID: model.active?.id, database: model.database)
        let colorHex = model.active?.color ?? "#4c9aff"
        if colorHex != shownColorHex {
            shownColorHex = colorHex
            shownColor = UIColor(hex: colorHex)
            colorDot.backgroundColor = shownColor
        }
        let color = shownColor
        let redis = model.active?.engine == .redis
        titleLabel.text = model.active?.name ?? "Anybase"
        subtitle.text = "\(model.active?.engine.title ?? "") · \(model.database)"
        if model.active?.id != shownActive || (model.showingTable && !shownShowingTable) { explorer?.dismiss(animated: true) }
        shownActive = model.active?.id; shownShowingTable = model.showingTable

        let tabsKey = TabsSignature(redis: redis, showingTable: model.showingTable, selectedTable: model.selectedTable?.table, colorHex: colorHex)
        if tabsKey != shownTabs {
            shownTabs = tabsKey
            tabs.arrangedSubviews.forEach { $0.removeFromSuperview() }
            tabs.addArrangedSubview(tab(redis ? "Redis" : "SQL", icon: "chevron.left.forwardslash.chevron.right", active: !model.showingTable, color: color) { [weak self] in self?.model.showQuery() })
            if let table = model.selectedTable {
                tabs.addArrangedSubview(tab(table.table, icon: redis ? "key" : "tablecells", active: model.showingTable, color: color) { [weak self] in self?.model.showTable() })
            }
        }

        queryBar.isHidden = model.showingTable; editorBox.isHidden = model.showingTable
        tableBar.isHidden = !model.showingTable || model.selectedTable == nil
        editorTitle.text = redis ? "Command" : "SQL editor"
        refreshQuery.isEnabled = model.lastExecuted != nil
        run.isEnabled = !model.sql.allSatisfy(\.isWhitespace)
        if editor.text != model.sql { editor.text = model.sql }
        editor.accessibilityLabel = redis ? "Redis command editor" : "SQL editor"
        if let table = model.selectedTable {
            let tableBarKey = TableBarSignature(redis: redis, schema: table.schema, table: table.table, colorHex: colorHex)
            if tableBarKey != shownTableBar {
                shownTableBar = tableBarKey
                tableIcon.image = UIImage(systemName: redis ? "key" : "tablecells"); tableIcon.tintColor = color
                tableTitle.text = "\(table.schema).\(table.table)"
            }
        } else {
            shownTableBar = nil
        }

        let data = model.grid
        grid.show(data)
        if shownGridID != data.id {
            shownGridID = data.id
            rowsLabel.text = data.rows.isEmpty ? "0 rows" : "Rows \(data.offset + 1)–\(data.offset + data.rows.count)"
            truncated.isHidden = !data.truncated
            previousPage.isEnabled = data.offset > 0; nextPage.isEnabled = data.hasMore
            pageLabel.text = "Page \(data.offset / data.limit + 1)"
        }
        for view in [previousPage!, pageLabel, nextPage!] { view.isHidden = !model.showingTable }
    }

    private func tab(_ title: String, icon: String, active: Bool, color: UIColor, action: @escaping () -> Void) -> UIView {
        let tab = button(title, image: icon, height: 38, action: action)
        var config = tab.configuration; config?.contentInsets = .init(top: 0, leading: 12, bottom: 0, trailing: 12); tab.configuration = config
        tab.backgroundColor = active ? Graphite.bg : Graphite.chrome
        if active { tab.accessibilityTraits.insert(.selected) }
        let indicator = UIView(); indicator.backgroundColor = active ? color : .clear
        tab.addSubview(indicator); indicator.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([indicator.topAnchor.constraint(equalTo: tab.topAnchor), indicator.heightAnchor.constraint(equalToConstant: 2),
                                     indicator.leadingAnchor.constraint(equalTo: tab.leadingAnchor), indicator.trailingAnchor.constraint(equalTo: tab.trailingAnchor)])
        return tab
    }

    private func showExplorer() {
        let sheet = UIViewController()
        let list = SourceListView(model: model, state: explorerState) { [weak sheet] in sheet?.dismiss(animated: true) }
        sheet.view.backgroundColor = Graphite.sidebar
        sheet.view.addSubview(list); list.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            list.topAnchor.constraint(equalTo: sheet.view.topAnchor), list.bottomAnchor.constraint(equalTo: sheet.view.safeAreaLayoutGuide.bottomAnchor),
            list.leadingAnchor.constraint(equalTo: sheet.view.safeAreaLayoutGuide.leadingAnchor), list.trailingAnchor.constraint(equalTo: sheet.view.safeAreaLayoutGuide.trailingAnchor),
        ])
        sheet.sheetPresentationController?.detents = [.large()]
        explorer = sheet
        topPresenter.present(sheet, animated: true)
    }
}

/// Preserves expanded schema folders and filter text across Explorer sheet
/// open/close and layout switches; resets when the active profile or database changes.
@MainActor
final class ExplorerState {
    private struct Scope: Equatable {
        let profileID: String?
        let database: String
    }
    var expanded: Set<SchemaItem.ID> = []
    var filter = ""
    private var scope: Scope?

    func sync(profileID: String?, database: String) {
        let next = Scope(profileID: profileID, database: database)
        guard scope != next else { return }
        scope = next
        expanded.removeAll()
        filter = ""
    }
}

/// Connections, the active connection's database, and its schema tree.
@MainActor
final class SourceListView: UIView {
    let model: AppModel
    private let state: ExplorerState
    private let close: (() -> Void)?
    private var renderer: ModelRenderer?
    private let activeRow = vstack([]), otherRows = vstack([])
    private let activeSection = vstack([])
    private let databasePicker = UIButton(configuration: .plain())
    private let filter = GraphiteTextField(placeholder: "Filter schema", identifier: "schema-filter")
    private let tree = vstack([], spacing: 2)
    private let schemaTitle = label(size: 11, bold: true, color: Graphite.muted)
    private var refreshSchema: UIButton!, addConnection: UIButton!
    private struct ProfilesSignature: Equatable { let profiles: [Profile]; let activeID: String? }
    private struct DatabasesSignature: Equatable { let databases: [String]; let database: String }
    private struct TreeSignature: Equatable {
        let schemaRevision: Int
        let filter: String
        let expanded: Set<SchemaItem.ID>
        let selectedSchema: String?
        let selectedTable: String?
        let showingTable: Bool
        let activeColor: String?
        let activeEngine: Engine?
    }
    private struct FilteredNode {
        let item: SchemaItem
        let children: [FilteredNode]
    }
    private var needsRender = false
    private var shownProfiles: ProfilesSignature?
    private var shownDatabases: DatabasesSignature?
    private var shownTree: TreeSignature?

    override var isHidden: Bool {
        didSet {
            if !isHidden && needsRender { render() }
        }
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil && !isHidden && needsRender { render() }
    }

    init(model: AppModel, state: ExplorerState, close: (() -> Void)?) {
        self.model = model; self.state = state; self.close = close
        super.init(frame: .zero)
        backgroundColor = Graphite.sidebar
        var header: [UIView] = [symbol("cylinder", color: Graphite.accent), label("Anybase", size: 14, bold: true), spacer()]
        if let close { header.append(button("Done", size: 15, action: close)) }
        let top = hstack(header).padded(.init(top: 12, left: 12, bottom: 12, right: 12))

        var picker = UIButton.Configuration.plain()
        picker.indicator = .popup; picker.baseForegroundColor = Graphite.accent; picker.contentInsets = .init(top: 0, leading: 12, bottom: 0, trailing: 12)
        databasePicker.configuration = picker
        databasePicker.showsMenuAsPrimaryAction = true
        databasePicker.contentHorizontalAlignment = .leading; databasePicker.accessibilityIdentifier = "database-picker"
        databasePicker.size(nil, 36)
        refreshSchema = button(nil, image: "arrow.clockwise") { [weak self] in self?.model.loadSchema() }
        refreshSchema.accessibilityLabel = "Refresh schema"; refreshSchema.size(44, 44)
        filter.text = state.filter
        filter.addAction(UIAction { [weak self] _ in
            guard let self else { return }
            self.state.filter = self.filter.text ?? ""
            self.renderTree()
        }, for: .editingChanged)
        filter.returnKeyType = .done
        filter.addAction(UIAction { [weak self] _ in self?.filter.resignFirstResponder() }, for: .editingDidEndOnExit)
        let divider = UIView(); divider.backgroundColor = Graphite.border; divider.size(nil, 0.5)
        for view in [divider.padded(.init(top: 8, left: 0, bottom: 8, right: 0)), sectionLabel("Database"), databasePicker.padded(.init(top: 0, left: 8, bottom: 0, right: 8)),
                     hstack([schemaTitle, spacer(), refreshSchema]).padded(.init(top: 0, left: 12, bottom: 0, right: 0)),
                     filter.padded(.init(top: 8, left: 8, bottom: 8, right: 8)), tree] {
            activeSection.addArrangedSubview(view)
        }

        let scroll = UIScrollView(); scroll.alwaysBounceVertical = true; scroll.accessibilityIdentifier = "source-list-scroll"
        scroll.keyboardDismissMode = .onDrag
        let content = vstack([sectionLabel("Connections"), activeRow, activeSection, otherRows])
        scroll.addSubview(content); content.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            content.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor),
            content.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor),
            content.leadingAnchor.constraint(equalTo: scroll.frameLayoutGuide.leadingAnchor),
            content.trailingAnchor.constraint(equalTo: scroll.frameLayoutGuide.trailingAnchor),
        ])
        addConnection = button("New connection", image: "plus", size: 13) { [weak self] in self?.edit(ProfileDraft()) }
        addConnection.contentHorizontalAlignment = .leading; addConnection.size(nil, 44)
        let bottom = addConnection.padded(.init(top: 0, left: 12, bottom: 0, right: 12)); bottom.topBorder()
        let column = vstack([top, scroll, bottom])
        addSubview(column); column.pin(to: self)
        renderer = ModelRenderer(model) { [weak self] in self?.render() }
        render()
    }
    required init?(coder: NSCoder) { fatalError() }

    private func sectionLabel(_ text: String) -> UIView { label(text, size: 11, bold: true, color: Graphite.muted).padded(.init(top: 5, left: 12, bottom: 5, right: 12)) }

    private func render() {
        if isHidden {
            needsRender = true
            return
        }
        needsRender = false
        state.sync(profileID: model.active?.id, database: model.database)
        if filter.text != state.filter { filter.text = state.filter }
        let active = model.active
        let profilesKey = ProfilesSignature(profiles: model.profiles, activeID: active?.id)
        if profilesKey != shownProfiles {
            shownProfiles = profilesKey
            for stack in [activeRow, otherRows] { stack.arrangedSubviews.forEach { $0.removeFromSuperview() } }
            for profile in model.profiles { (profile.id == active?.id ? activeRow : otherRows).addArrangedSubview(row(profile)) }
        }
        let enabled = !model.loading
        for stack in [activeRow, otherRows] {
            for case let control as UIControl in stack.arrangedSubviews { control.isEnabled = enabled }
        }
        activeSection.isHidden = active == nil
        schemaTitle.text = active?.engine == .redis ? "Keys" : "Schema"
        let databasesKey = DatabasesSignature(databases: model.databases, database: model.database)
        if databasesKey != shownDatabases {
            shownDatabases = databasesKey
            var picker = databasePicker.configuration
            picker?.attributedTitle = AttributedString(model.database, attributes: AttributeContainer([.font: Graphite.font(13)]))
            databasePicker.configuration = picker
            databasePicker.menu = UIMenu(children: model.databases.map { name in
                UIAction(title: name, state: name == model.database ? .on : .off) { [weak self] _ in self?.model.switchDatabase(name) }
            })
        }
        refreshSchema.isEnabled = enabled; addConnection.isEnabled = enabled
        databasePicker.isEnabled = enabled; filter.isEnabled = enabled
        renderTree()
        for case let control as UIControl in tree.arrangedSubviews { control.isEnabled = enabled }
    }

    private func row(_ profile: Profile) -> UIView {
        let isActive = model.active?.id == profile.id
        let details = vstack([label(profile.name), label("\(profile.engine.title) · \(profile.host)", size: 11, color: Graphite.faint)], spacing: 2, alignment: .leading)
        let content = hstack([dot(UIColor(hex: profile.color)), details, spacer()], spacing: 9)
        content.isUserInteractionEnabled = false
        let row = UIButton(primaryAction: UIAction { [weak self] _ in
            guard let self else { return }
            if isActive { close?() } else if model.isDemo { model.connect(profile); close?() } else { edit(ProfileDraft(profile)) }
        })
        row.addSubview(content); content.pin(to: row, insets: .init(top: 0, left: 10, bottom: 0, right: 10))
        row.backgroundColor = isActive ? UIColor.white.withAlphaComponent(0.06) : .clear; row.layer.cornerRadius = 6
        row.accessibilityLabel = profile.name; row.accessibilityIdentifier = "source-profile-\(profile.id)"
        row.isEnabled = !model.loading; row.size(nil, 44)
        return row
    }

    private func renderTree() {
        let filterText = state.filter
        let key = TreeSignature(
            schemaRevision: model.schemaRevision,
            filter: filterText,
            expanded: state.expanded,
            selectedSchema: model.selectedTable?.schema,
            selectedTable: model.selectedTable?.table,
            showingTable: model.showingTable,
            activeColor: model.active?.color,
            activeEngine: model.active?.engine
        )
        guard key != shownTree else { return }
        shownTree = key
        tree.arrangedSubviews.forEach { $0.removeFromSuperview() }
        let redis = model.active?.engine == .redis
        let color = UIColor(hex: model.active?.color ?? "#4c9aff")
        if filterText.isEmpty {
            addUnfiltered(model.schema, depth: 0, redis: redis, color: color)
        } else {
            let filtered = Self.filterNodes(model.schema, query: filterText)
            addFiltered(filtered, depth: 0, redis: redis, color: color)
        }
    }

    private static func wrapUnfiltered(_ node: SchemaItem) -> FilteredNode {
        FilteredNode(item: node, children: (node.children ?? []).map(wrapUnfiltered))
    }

    /// Single bottom-up O(N) pass that retains matching nodes and their ancestor branches.
    private static func filterNodes(_ items: [SchemaItem], query: String) -> [FilteredNode] {
        items.compactMap { node in
            if node.name.localizedCaseInsensitiveContains(query) {
                return FilteredNode(item: node, children: (node.children ?? []).map(wrapUnfiltered))
            }
            let matched = filterNodes(node.children ?? [], query: query)
            guard !matched.isEmpty else { return nil }
            return FilteredNode(item: node, children: matched)
        }
    }

    private func appendRow(for node: SchemaItem, depth: Int, redis: Bool, color: UIColor) {
        let indent = CGFloat(depth) * 14
        let item: UIButton
        if let schema = node.schema, let table = node.table {
            item = button(node.name, image: redis ? "key" : "tablecells", size: 12.5) { [weak self] in
                self?.model.browse(schema: schema, table: table); self?.close?()
            }
            var config = item.configuration; config?.contentInsets = .init(top: 0, leading: 22 + indent, bottom: 0, trailing: 8); item.configuration = config
            let selected = model.showingTable && model.selectedTable?.schema == schema && model.selectedTable?.table == table
            item.backgroundColor = selected ? color.withAlphaComponent(0.18) : .clear
        } else {
            let open = state.expanded.contains(node.id)
            item = button(node.name, image: "folder", size: 12.5) { [weak self] in
                guard let self else { return }
                if self.state.expanded.contains(node.id) { self.state.expanded.remove(node.id) } else { self.state.expanded.insert(node.id) }
                self.renderTree()
            }
            var config = item.configuration; config?.contentInsets = .init(top: 0, leading: 26 + indent, bottom: 0, trailing: 10); item.configuration = config
            let chevron = symbol(open ? "chevron.down" : "chevron.right", size: 9, color: Graphite.faint)
            item.addSubview(chevron); chevron.translatesAutoresizingMaskIntoConstraints = false
            chevron.leadingAnchor.constraint(equalTo: item.leadingAnchor, constant: 10 + indent).isActive = true
            chevron.centerYAnchor.constraint(equalTo: item.centerYAnchor).isActive = true
            item.accessibilityValue = open ? "Expanded" : "Collapsed"
        }
        item.contentHorizontalAlignment = .leading
        item.accessibilityLabel = node.name; item.accessibilityIdentifier = "schema-item-\(node.name)"
        item.isEnabled = !model.loading; item.size(nil, 36)
        tree.addArrangedSubview(item)
    }

    private func addUnfiltered(_ items: [SchemaItem], depth: Int, redis: Bool, color: UIColor) {
        for node in items {
            appendRow(for: node, depth: depth, redis: redis, color: color)
            if node.table == nil, state.expanded.contains(node.id) {
                addUnfiltered(node.children ?? [], depth: depth + 1, redis: redis, color: color)
            }
        }
    }

    private func addFiltered(_ nodes: [FilteredNode], depth: Int, redis: Bool, color: UIColor) {
        for node in nodes {
            appendRow(for: node.item, depth: depth, redis: redis, color: color)
            if node.item.table == nil, !node.children.isEmpty {
                addFiltered(node.children, depth: depth + 1, redis: redis, color: color)
            }
        }
    }

    private func edit(_ draft: ProfileDraft) {
        guard let presenter = window?.rootViewController?.topPresenter else { return }
        presenter.present(ProfileFormViewController(model: model, draft: draft), animated: true)
    }
}

/// The result grid: a fixed header row over vertically scrolling rows, both
/// inside one horizontal scroll view. Only visible rows have views.
final class GridView: UIView {
    static let columnWidth: CGFloat = 166, rowHeight: CGFloat = 32
    private let horizontal = UIScrollView()
    private let content = UIView()
    private let header = UIStackView()
    private let rows = RowsView()
    private let empty = vstack([symbol("tablecells"), label("No results"), label("Run a query or choose a table.", size: 11, color: Graphite.faint)], spacing: 10, alignment: .center)
    private var width: NSLayoutConstraint!
    private var columns: [String] = []
    private var shownGridID: UUID?

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = Graphite.bg
        horizontal.accessibilityIdentifier = "results-grid"; horizontal.alwaysBounceVertical = false
        addSubview(horizontal); horizontal.pin(to: self)
        horizontal.addSubview(content); content.translatesAutoresizingMaskIntoConstraints = false
        width = content.widthAnchor.constraint(equalToConstant: 0)
        NSLayoutConstraint.activate([
            content.leadingAnchor.constraint(equalTo: horizontal.contentLayoutGuide.leadingAnchor),
            content.trailingAnchor.constraint(equalTo: horizontal.contentLayoutGuide.trailingAnchor),
            content.topAnchor.constraint(equalTo: horizontal.contentLayoutGuide.topAnchor),
            content.bottomAnchor.constraint(equalTo: horizontal.contentLayoutGuide.bottomAnchor),
            content.heightAnchor.constraint(equalTo: horizontal.frameLayoutGuide.heightAnchor), width,
        ])
        header.axis = .horizontal; header.backgroundColor = Graphite.gridHeader; header.bottomBorder()
        rows.accessibilityIdentifier = "results-rows"; rows.alwaysBounceVertical = true
        for view in [header, rows] { content.addSubview(view); view.translatesAutoresizingMaskIntoConstraints = false }
        NSLayoutConstraint.activate([
            header.topAnchor.constraint(equalTo: content.topAnchor), header.heightAnchor.constraint(equalToConstant: 34),
            header.leadingAnchor.constraint(equalTo: content.leadingAnchor), header.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            rows.topAnchor.constraint(equalTo: header.bottomAnchor), rows.bottomAnchor.constraint(equalTo: content.bottomAnchor),
            rows.leadingAnchor.constraint(equalTo: content.leadingAnchor), rows.trailingAnchor.constraint(equalTo: content.trailingAnchor),
        ])
        addSubview(empty); empty.translatesAutoresizingMaskIntoConstraints = false
        empty.centerXAnchor.constraint(equalTo: centerXAnchor).isActive = true
        empty.centerYAnchor.constraint(equalTo: centerYAnchor).isActive = true
    }
    required init?(coder: NSCoder) { fatalError() }

    func show(_ data: GridData) {
        guard shownGridID != data.id else { return }
        shownGridID = data.id
        empty.isHidden = !data.columns.isEmpty; horizontal.isHidden = data.columns.isEmpty
        if columns != data.columns {
            columns = data.columns
            header.arrangedSubviews.forEach { $0.removeFromSuperview() }
            for (index, column) in columns.enumerated() {
                let title = label(column, size: 11, bold: true)
                title.accessibilityIdentifier = "result-column-\(index)"
                header.addArrangedSubview(title.padded(.init(top: 0, left: 8, bottom: 0, right: 8)).size(Self.columnWidth, nil))
            }
            width.constant = CGFloat(columns.count) * Self.columnWidth
            horizontal.contentOffset.x = 0
        }
        rows.show(data)
    }
}

final class RowsView: UIScrollView {
    private var data = GridData()
    private var shownID: UUID?
    private var visible: [Int: RowView] = [:]
    private var pool: [RowView] = []
    private var recycleBuffer: [Int] = []

    func show(_ data: GridData) {
        guard shownID != data.id else { return }
        let reset = shownID == nil || data.offset != self.data.offset || data.rows.count != self.data.rows.count || data.columns != self.data.columns
        shownID = data.id
        self.data = data
        for view in visible.values {
            view.prepareForReuse()
            view.removeFromSuperview()
            if !data.rows.isEmpty { pool.append(view) }
        }
        visible = [:]
        if data.rows.isEmpty { pool.removeAll() }
        contentSize = CGSize(width: 1, height: CGFloat(data.rows.count) * GridView.rowHeight)
        if reset { contentOffset.y = -adjustedContentInset.top }
        setNeedsLayout()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard !data.rows.isEmpty else { return }
        let first = max(0, Int(contentOffset.y / GridView.rowHeight) - 2)
        let last = min(data.rows.count - 1, Int((contentOffset.y + bounds.height) / GridView.rowHeight) + 2)
        guard first <= last else { return }
        recycleBuffer.removeAll(keepingCapacity: true)
        for index in visible.keys where !(first...last).contains(index) {
            recycleBuffer.append(index)
        }
        for index in recycleBuffer {
            if let view = visible.removeValue(forKey: index) {
                view.prepareForReuse()
                view.removeFromSuperview()
                pool.append(view)
            }
        }
        for index in first...last where visible[index] == nil {
            let view = pool.popLast() ?? RowView()
            view.configure(index: index, row: data.rows[index], columns: data.columns)
            view.frame = CGRect(x: 0, y: CGFloat(index) * GridView.rowHeight, width: bounds.width, height: GridView.rowHeight)
            addSubview(view); visible[index] = view
        }
        for (index, view) in visible {
            let targetY = CGFloat(index) * GridView.rowHeight
            if view.frame.size.width != bounds.width || view.frame.origin.y != targetY {
                view.frame = CGRect(x: 0, y: targetY, width: bounds.width, height: GridView.rowHeight)
            }
        }
    }
}

/// One result row: one label per column, read by VoiceOver as a single element.
final class RowView: UIView {
    private let separator = UIView()
    private var labels: [UILabel] = []
    private var rowIndex = 0
    private var rowValues: [Any] = []
    private var rowColumns: [String] = []
    override init(frame: CGRect) {
        super.init(frame: frame)
        isAccessibilityElement = true
        separator.backgroundColor = Graphite.hairline
        addSubview(separator)
    }
    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() {
        super.layoutSubviews()
        separator.frame = CGRect(x: 0, y: bounds.height - 0.5, width: bounds.width, height: 0.5)
    }

    func prepareForReuse() {
        rowValues = []
        rowColumns = []
        for cell in labels { cell.text = nil }
    }

    override var accessibilityLabel: String? {
        get {
            var parts: [String] = []
            parts.reserveCapacity(rowColumns.count + 1)
            parts.append("Row \(rowIndex + 1)")
            for (offset, column) in rowColumns.enumerated() {
                parts.append("\(column): \(offset < rowValues.count ? cellText(rowValues[offset]) : "")")
            }
            return parts.joined(separator: ", ")
        }
        set { super.accessibilityLabel = newValue }
    }

    func configure(index: Int, row: [Any], columns: [String]) {
        rowIndex = index
        rowValues = row
        rowColumns = columns
        while labels.count < columns.count {
            let cell = label(size: 12); cell.frame = CGRect(x: CGFloat(labels.count) * GridView.columnWidth + 8, y: 0, width: GridView.columnWidth - 16, height: GridView.rowHeight)
            addSubview(cell); labels.append(cell)
        }
        // Trim excess hidden labels when a narrow result replaces a much wider one.
        if labels.count > max(columns.count * 2, 16) {
            while labels.count > columns.count {
                labels.removeLast().removeFromSuperview()
            }
        }
        for (column, cell) in labels.enumerated() {
            cell.isHidden = column >= columns.count
            guard column < columns.count else {
                cell.text = nil
                continue
            }
            let value: Any? = column < row.count ? row[column] : nil
            cell.text = value.map(cellText) ?? ""
            cell.textColor = value is NSNull ? Graphite.faint : Graphite.text
        }
        accessibilityIdentifier = "result-row-\(index + 1)"
    }
}

private func cellText(_ value: Any) -> String {
    if value is NSNull { return "NULL" }
    let raw: String
    if let text = value as? String {
        raw = String(text.prefix(200))
    } else if value is NSNumber {
        raw = String(display(value).prefix(200))
    } else if value is [Any] || value is [String: Any] {
        var out = ""
        out.reserveCapacity(204)
        var remaining = 200
        appendJSONPreview(value, into: &out, remaining: &remaining)
        raw = out
    } else {
        raw = String(display(value).prefix(200))
    }
    return raw.contains("\n") ? raw.replacingOccurrences(of: "\n", with: " ") : raw
}

private func appendBounded(_ chunk: String, into out: inout String, remaining: inout Int) {
    guard remaining > 0 else { return }
    if chunk.count <= remaining {
        out.append(chunk)
        remaining -= chunk.count
    } else {
        out.append(contentsOf: chunk.prefix(remaining))
        remaining = 0
    }
}

private func appendJSONString(_ text: String, into out: inout String, remaining: inout Int) {
    appendBounded("\"", into: &out, remaining: &remaining)
    for scalar in text.unicodeScalars {
        guard remaining > 0 else { return }
        switch scalar {
        case "\"": appendBounded("\\\"", into: &out, remaining: &remaining)
        case "\\": appendBounded("\\\\", into: &out, remaining: &remaining)
        case "\n": appendBounded("\\n", into: &out, remaining: &remaining)
        case "\r": appendBounded("\\r", into: &out, remaining: &remaining)
        case "\t": appendBounded("\\t", into: &out, remaining: &remaining)
        default:
            if scalar.value < 0x20 {
                appendBounded(String(format: "\\u%04x", scalar.value), into: &out, remaining: &remaining)
            } else {
                out.unicodeScalars.append(scalar)
                remaining -= 1
            }
        }
    }
    appendBounded("\"", into: &out, remaining: &remaining)
}

private func appendJSONPreview(_ value: Any, into out: inout String, remaining: inout Int) {
    guard remaining > 0 else { return }
    if value is NSNull {
        appendBounded("null", into: &out, remaining: &remaining)
    } else if let text = value as? String {
        appendJSONString(text, into: &out, remaining: &remaining)
    } else if let number = value as? NSNumber {
        appendBounded(display(number), into: &out, remaining: &remaining)
    } else if let array = value as? [Any] {
        appendBounded("[", into: &out, remaining: &remaining)
        for (index, item) in array.enumerated() {
            guard remaining > 0 else { return }
            if index > 0 { appendBounded(",", into: &out, remaining: &remaining) }
            appendJSONPreview(item, into: &out, remaining: &remaining)
        }
        appendBounded("]", into: &out, remaining: &remaining)
    } else if let dict = value as? [String: Any] {
        appendBounded("{", into: &out, remaining: &remaining)
        if dict.count <= 128 {
            for (index, key) in dict.keys.sorted().enumerated() {
                guard remaining > 0 else { return }
                if index > 0 { appendBounded(",", into: &out, remaining: &remaining) }
                appendJSONString(key, into: &out, remaining: &remaining)
                appendBounded(":", into: &out, remaining: &remaining)
                appendJSONPreview(dict[key] ?? NSNull(), into: &out, remaining: &remaining)
            }
        } else {
            var first = true
            for (key, item) in dict {
                guard remaining > 0 else { return }
                if !first { appendBounded(",", into: &out, remaining: &remaining) }
                first = false
                appendJSONString(key, into: &out, remaining: &remaining)
                appendBounded(":", into: &out, remaining: &remaining)
                appendJSONPreview(item, into: &out, remaining: &remaining)
            }
        }
        appendBounded("}", into: &out, remaining: &remaining)
    } else {
        appendBounded(String(describing: value), into: &out, remaining: &remaining)
    }
}
