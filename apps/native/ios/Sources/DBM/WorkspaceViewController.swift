import UIKit
import UniformTypeIdentifiers

/// The workbench: a persistent source list at 700pt and wider, otherwise an
/// Explorer sheet; query and table tabs over one result grid. Table tabs
/// stage edits, deletes and new rows on writable connections and apply them
/// after a review, as the desktop table view does.
@MainActor
final class WorkspaceViewController: UIViewController, UITextViewDelegate {
    let model: AppModel
    private var renderer: ModelRenderer?
    private var sidebar: SourceListView?
    private var rootRow: UIStackView!
    private let titleLabel = label(size: 13, bold: true), subtitle = label(size: 11, color: Graphite.faint)
    private let readOnlyBadge = badge("Read-only")
    private let colorDot = dot(Graphite.accent)
    private var explorerButton: UIButton!
    private let tabs = hstack([], spacing: 1)
    private let queryBar = UIView(), tableBar = UIView()
    private let editorTitle = label(color: Graphite.secondary)
    private var historyButton: UIButton!, refreshQuery: UIButton!, run: UIButton!
    private let tableIcon = UIImageView(), tableTitle = label()
    private var filterButton: UIButton!, refreshTable: UIButton!, addRowButton: UIButton!, selectButton: UIButton!, moreButton: UIButton!
    private let editor = UITextView()
    private let editorBox = UIView()
    private let messageBar = UIView(), messageLabel = label(size: 12)
    private let grid = GridView()
    private let pendingBar = UIView(), pendingTitle = label(size: 12, bold: true), pendingSummary = label(size: 11, color: Graphite.muted)
    private let pendingDot = dot(Graphite.modified)
    private var discardButton: UIButton!, reviewButton: UIButton!
    private let selectionBar = UIView(), selectionLabel = label(size: 12)
    private var copySelectedButton: UIButton!, deleteSelectedButton: UIButton!
    private let rowsLabel = label(size: 11, color: Graphite.muted)
    private let truncated = label("Results truncated at 10,000 rows", size: 11, color: Graphite.muted)
    private let pageLabel = label(size: 11)
    private var previousPage: UIButton!, nextPage: UIButton!
    private struct TabsSignature: Equatable { let redis: Bool; let showingTable: Bool; let table: String?; let colorHex: String }
    private weak var explorer: UIViewController?
    private var shownActive: String?, shownShowingTable = false, wide = false
    private var shownColorHex: String?
    private var shownColor: UIColor = Graphite.accent
    private var shownTabs: TabsSignature?
    private let explorerState = ExplorerState()

    init(model: AppModel) { self.model = model; super.init(nibName: nil, bundle: nil) }
    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        view.backgroundColor = Graphite.bg
        explorerButton = button(nil, image: "sidebar.left", size: 13) { [weak self] in self?.showExplorer() }
        explorerButton.accessibilityLabel = "Explorer"; explorerButton.accessibilityIdentifier = "explorer"; explorerButton.size(44, 44)
        let disconnect = button(nil, image: "rectangle.portrait.and.arrow.right", size: 13) { [weak self] in self?.model.disconnect() }
        disconnect.accessibilityLabel = "Disconnect"; disconnect.size(44, 44)
        readOnlyBadge.accessibilityIdentifier = "read-only-badge"
        let titleRow = hstack([titleLabel, readOnlyBadge], spacing: 6)
        let header = hstack([colorDot, vstack([titleRow, subtitle], spacing: 1, alignment: .leading), spacer(), explorerButton, disconnect], spacing: 9)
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

        historyButton = iconButton("clock.arrow.circlepath", "History", id: "query-history") { [weak self] in self?.showHistory() }
        refreshQuery = button("Refresh", image: "arrow.clockwise", style: .secondary, height: 36) { [weak self] in self?.model.refresh() }
        refreshQuery.accessibilityIdentifier = "refresh-query"
        run = button("Run", image: "play.fill", style: .primary, height: 36) { [weak self] in self?.runFromEditor() }
        run.accessibilityIdentifier = "run-query"
        editorTitle.font = Graphite.font(12)
        editorTitle.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        bar(queryBar, [editorTitle, spacer(), historyButton, refreshQuery, run], spacing: 6)

        tableIcon.contentMode = .center; tableIcon.setContentHuggingPriority(.required, for: .horizontal)
        tableTitle.lineBreakMode = .byTruncatingHead
        tableTitle.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        filterButton = iconButton("line.3.horizontal.decrease.circle", "Filters and sort", id: "table-filters") { [weak self] in self?.showFilters() }
        refreshTable = iconButton("arrow.clockwise", "Refresh", id: "refresh-table") { [weak self] in self?.model.refresh() }
        addRowButton = iconButton("plus", "Add row", id: "add-row") { [weak self] in self?.addRow() }
        selectButton = iconButton("checkmark.circle", "Select rows", id: "select-rows") { [weak self] in self?.toggleSelecting() }
        moreButton = iconButton("ellipsis.circle", "More", id: "table-more") {}
        moreButton.showsMenuAsPrimaryAction = true
        moreButton.menu = UIMenu(children: [UIDeferredMenuElement.uncached { [weak self] provide in provide(self?.moreMenu() ?? []) }])
        bar(tableBar, [tableIcon, tableTitle, spacer(), filterButton, refreshTable, addRowButton, selectButton, moreButton], spacing: 2)

        editor.font = Graphite.font(12); editor.textColor = Graphite.text; editor.backgroundColor = Graphite.bg; editor.tintColor = Graphite.accent
        editor.autocorrectionType = .no; editor.autocapitalizationType = .none; editor.spellCheckingType = .no
        editor.smartQuotesType = .no; editor.smartDashesType = .no; editor.smartInsertDeleteType = .no
        editor.accessibilityIdentifier = "query-editor"; editor.delegate = self
        editorBox.backgroundColor = Graphite.bg
        editorBox.addSubview(editor); editor.pin(to: editorBox, insets: .init(top: 8, left: 8, bottom: 8, right: 8))
        let preferred = editor.heightAnchor.constraint(equalToConstant: 170); preferred.priority = .defaultHigh
        NSLayoutConstraint.activate([preferred, editor.heightAnchor.constraint(greaterThanOrEqualToConstant: 112)])

        messageLabel.numberOfLines = 3; messageLabel.accessibilityIdentifier = "table-message"
        let closeMessage = iconButton("xmark", "Dismiss message", id: "dismiss-message") { [weak self] in
            self?.model.table?.message = nil; self?.model.tableChanged()
        }
        let messageRow = hstack([messageLabel, spacer(), closeMessage], spacing: 8)
        messageBar.addSubview(messageRow); messageRow.pin(to: messageBar, insets: .init(top: 2, left: 12, bottom: 2, right: 4))
        messageBar.backgroundColor = Graphite.chrome; messageBar.bottomBorder()

        grid.onTap = { [weak self] row, column in self?.tapped(row: row, column: column) }
        grid.onHeaderTap = { [weak self] column in self?.sort(by: column) }
        grid.menu = { [weak self] row in self?.rowMenu(row) }
        let gridMinimum = grid.heightAnchor.constraint(greaterThanOrEqualToConstant: 80); gridMinimum.priority = .init(800)
        gridMinimum.isActive = true

        pendingTitle.accessibilityIdentifier = "pending-title"
        pendingSummary.lineBreakMode = .byTruncatingTail
        pendingSummary.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        discardButton = button("Discard", style: .secondary, height: 36) { [weak self] in self?.model.table?.discardAll(); self?.model.tableChanged() }
        discardButton.accessibilityIdentifier = "discard-changes"
        reviewButton = button("Review", style: .primary, height: 36) { [weak self] in self?.showReview() }
        reviewButton.accessibilityIdentifier = "review-changes"
        let pendingRow = hstack([pendingDot, vstack([pendingTitle, pendingSummary], spacing: 1, alignment: .leading), spacer(), discardButton, reviewButton], spacing: 8)
        pendingBar.addSubview(pendingRow); pendingRow.pin(to: pendingBar, insets: .init(top: 0, left: 12, bottom: 0, right: 12))
        pendingBar.backgroundColor = Graphite.chrome; pendingBar.size(nil, 52); pendingBar.topBorder()

        selectionLabel.accessibilityIdentifier = "selection-count"
        copySelectedButton = button("Copy CSV", image: "doc.on.doc", style: .secondary, height: 36) { [weak self] in self?.copySelectedRows() }
        copySelectedButton.accessibilityIdentifier = "copy-selected"
        deleteSelectedButton = button("Delete", image: "trash", style: .secondary, height: 36) { [weak self] in self?.deleteSelectedRows() }
        deleteSelectedButton.accessibilityIdentifier = "delete-selected"
        let selectionRow = hstack([selectionLabel, spacer(), copySelectedButton, deleteSelectedButton], spacing: 8)
        selectionBar.addSubview(selectionRow); selectionRow.pin(to: selectionBar, insets: .init(top: 0, left: 12, bottom: 0, right: 12))
        selectionBar.backgroundColor = Graphite.chrome; selectionBar.size(nil, 52); selectionBar.topBorder()

        truncated.accessibilityIdentifier = "query-truncated"
        rowsLabel.accessibilityIdentifier = "rows-label"
        rowsLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        previousPage = button(nil, image: "chevron.left") { [weak self] in self?.model.previous() }
        previousPage.accessibilityLabel = "Previous"; previousPage.size(36, 44)
        nextPage = button(nil, image: "chevron.right") { [weak self] in self?.model.next() }
        nextPage.accessibilityLabel = "Next"; nextPage.size(36, 44)
        let footer = hstack([rowsLabel, spacer(), truncated, previousPage, pageLabel, nextPage], spacing: 8).padded(.init(top: 0, left: 12, bottom: 0, right: 12))
        footer.backgroundColor = Graphite.chrome; footer.size(nil, 44); footer.topBorder()

        let workbench = vstack([header, tabScroll, queryBar, editorBox, tableBar, messageBar, grid, pendingBar, selectionBar, footer])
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
        container.addSubview(stack); stack.pin(to: container, insets: .init(top: 0, left: 12, bottom: 0, right: 8))
        container.backgroundColor = Graphite.chrome; container.size(nil, 42); container.bottomBorder()
    }

    private func iconButton(_ image: String, _ title: String, id: String, action: @escaping () -> Void) -> UIButton {
        let control = button(nil, image: image, size: 15, action: action)
        control.accessibilityLabel = title; control.accessibilityIdentifier = id; control.size(36, 44)
        return control
    }

    private func setIcon(_ control: UIButton, _ name: String) {
        var config = control.configuration
        config?.image = UIImage(systemName: name, withConfiguration: UIImage.SymbolConfiguration(pointSize: 15))
        control.configuration = config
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
        readOnlyBadge.isHidden = !model.readOnly || model.active == nil
        subtitle.text = "\(model.active?.engine.title ?? "") · \(model.database)"
        if model.active?.id != shownActive || (model.showingTable && !shownShowingTable) { explorer?.dismiss(animated: true) }
        shownActive = model.active?.id; shownShowingTable = model.showingTable

        let tabsKey = TabsSignature(redis: redis, showingTable: model.showingTable, table: model.table?.table, colorHex: colorHex)
        if tabsKey != shownTabs {
            shownTabs = tabsKey
            tabs.arrangedSubviews.forEach { $0.removeFromSuperview() }
            tabs.addArrangedSubview(tab(redis ? "Redis" : "SQL", icon: "chevron.left.forwardslash.chevron.right", active: !model.showingTable, color: color) { [weak self] in self?.model.showQuery() })
            if let table = model.table {
                tabs.addArrangedSubview(tab(table.table, icon: redis ? "key" : "tablecells", active: model.showingTable, color: color) { [weak self] in self?.model.showTable() })
            }
        }

        let state = model.showingTable ? model.table : nil
        // A hidden editor would keep the keyboard over the table's bars.
        if state != nil, editor.isFirstResponder { editor.resignFirstResponder() }
        queryBar.isHidden = state != nil; editorBox.isHidden = state != nil
        tableBar.isHidden = state == nil
        editorTitle.text = redis ? "Command" : "SQL editor"
        refreshQuery.isEnabled = model.lastExecuted != nil
        run.isEnabled = !model.sql.allSatisfy(\.isWhitespace)
        if editor.text != model.sql { editor.text = model.sql }
        editor.accessibilityLabel = redis ? "Redis command editor" : "SQL editor"

        let message = state?.message
        messageBar.isHidden = message == nil
        messageLabel.text = message?.text
        messageLabel.textColor = message?.error == true ? Graphite.danger : Graphite.success

        if let state {
            renderTableBars(state, color: color, redis: redis)
            grid.show(tableSource(state))
        } else {
            pendingBar.isHidden = true; selectionBar.isHidden = true
            let data = model.queryGrid
            let rows = data.columns.isEmpty ? nil : data.rows.isEmpty ? "0 rows" : "Rows 1–\(formatCount(data.rows.count))"
            rowsLabel.text = [rows, data.affectedText].compactMap { $0 }.joined(separator: " · ")
            if rowsLabel.text?.isEmpty ?? true { rowsLabel.text = "0 rows" }
            truncated.isHidden = !data.truncated
            for view in [previousPage!, pageLabel, nextPage!] { view.isHidden = true }
            var source = GridSource(key: data.id, columns: data.columns, count: data.rows.count)
            if data.ran {
                source.emptyTitle = data.affectedText ?? "No rows returned"
                source.emptyDetail = data.notices.joined(separator: " · ")
            }
            source.row = { GridRowContent(values: data.rows[$0]) }
            grid.show(source)
        }
    }

    private func renderTableBars(_ state: TableState, color: UIColor, redis: Bool) {
        let page = state.page
        tableIcon.image = UIImage(systemName: redis ? "key" : "tablecells"); tableIcon.tintColor = color
        tableTitle.text = "\(state.schema).\(state.table)"
        filterButton.isEnabled = page != nil
        setIcon(filterButton, state.applied.isEmpty && state.order == nil ? "line.3.horizontal.decrease.circle" : "line.3.horizontal.decrease.circle.fill")
        addRowButton.isHidden = !model.canAddRows
        setIcon(selectButton, state.selecting ? "checkmark.circle.fill" : "checkmark.circle")
        selectButton.accessibilityLabel = state.selecting ? "Done selecting" : "Select rows"
        selectButton.isEnabled = page != nil

        let changes = state.changeCount
        pendingBar.isHidden = changes == 0 || state.selecting
        pendingTitle.text = "\(changes) pending \(changes == 1 ? "change" : "changes")"
        let edited = state.editedCount, deleted = state.deletedCount, inserted = state.inserts.count
        pendingSummary.text = [
            edited > 0 ? "\(edited) \(edited == 1 ? "edit" : "edits")" : nil, deleted > 0 ? "\(deleted) \(deleted == 1 ? "delete" : "deletes")" : nil,
            inserted > 0 ? "\(inserted) new" : nil,
        ].compactMap { $0 }.joined(separator: " · ")
        pendingDot.backgroundColor = deleted > 0 && edited == 0 && inserted == 0 ? Graphite.danger
            : inserted > 0 && edited == 0 && deleted == 0 ? Graphite.success : Graphite.modified

        selectionBar.isHidden = !state.selecting
        let count = state.selected.count
        selectionLabel.text = count == 0 ? "Tap rows to select" : "\(count) selected"
        copySelectedButton.isEnabled = count > 0
        deleteSelectedButton.isHidden = !model.tableEditable
        deleteSelectedButton.isEnabled = count > 0
        let restoring = count > 0 && state.selected.allSatisfy { state.pendingRow($0)?.deleted == true }
        var config = deleteSelectedButton.configuration
        config?.attributedTitle = AttributedString(restoring ? "Restore" : "Delete", attributes: AttributeContainer([.font: Graphite.font(12)]))
        config?.image = UIImage(systemName: restoring ? "arrow.uturn.backward" : "trash", withConfiguration: UIImage.SymbolConfiguration(pointSize: 12))
        deleteSelectedButton.configuration = config

        truncated.isHidden = true
        if let page {
            let total = page.total.map { " of \(formatCount($0))" } ?? ""
            rowsLabel.text = page.rows.isEmpty ? "No rows\(total)" : "Rows \(formatCount(page.offset + 1))–\(formatCount(page.offset + page.rows.count))\(total)"
            let pages = page.total.map { max(1, Int((Double($0) / Double(page.limit)).rounded(.up))) }
            pageLabel.text = "Page \(formatCount(page.offset / page.limit + 1))\(pages.map { " of \(formatCount($0))" } ?? "")"
            let paged = page.offset > 0 || page.hasMore
            for view in [previousPage!, pageLabel, nextPage!] { view.isHidden = !paged }
            previousPage.isEnabled = page.offset > 0 && !state.dirty
            nextPage.isEnabled = page.hasMore && !state.dirty
        } else {
            rowsLabel.text = "Couldn't load rows. Refresh to try again."
            for view in [previousPage!, pageLabel, nextPage!] { view.isHidden = true }
        }
    }

    /// The grid's view of a table page: staged values and their marks.
    private func tableSource(_ state: TableState) -> GridSource {
        guard let page = state.page else { return GridSource(emptyTitle: "No rows", emptyDetail: "Refresh to try again.") }
        var source = GridSource(key: page.id, revision: state.revision, columns: page.columns.map(\.name),
                                rightAligned: page.columns.map(\.numeric), count: state.rowCount)
        if let order = state.effectiveOrder, let index = page.columns.firstIndex(where: { $0.name == order.column }) {
            source.sort = (index, order.descending)
        }
        let defaults = Set(page.columns.indices.filter { page.columns[$0].hasDefault })
        source.row = { index in
            var content = GridRowContent(values: state.values(index))
            content.selected = state.selected.contains(index)
            if let pending = state.pendingRow(index) {
                if pending.inserted {
                    content.mark = .inserted; content.defaults = defaults
                } else if pending.deleted {
                    content.mark = .deleted
                } else {
                    content.mark = .modified
                    content.modified = Set(pending.changes.indices.filter {
                        pending.original.indices.contains($0) && !jsonValuesEqual(pending.changes[$0], pending.original[$0])
                    })
                }
            }
            return content
        }
        return source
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

    // MARK: Query

    /// Runs the statement under the cursor, or the selection, asking first
    /// when the core says it may change or remove many rows.
    private func runFromEditor() {
        guard let engine = model.active?.engine,
              let sql = Helpers.executionTarget(engine: engine, text: editor.text ?? "", selection: editor.selectedRange) else { return }
        // The keyboard would cover the results.
        editor.resignFirstResponder()
        guard Helpers.requiresConfirmation(engine: engine, text: sql) else { model.run(sql); return }
        let alert = UIAlertController(title: "Run this query?", message: "This query may change or remove many rows.\n\n\(sql.prefix(400))", preferredStyle: .alert)
        alert.addAction(UIAlertAction(title: "Run anyway", style: .destructive) { [weak self] _ in self?.model.run(sql) })
        alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        topPresenter.present(alert, animated: true)
    }

    private func showHistory() {
        editor.resignFirstResponder()
        let redis = model.active?.engine == .redis
        model.loadHistory { [weak self] in
            guard let self else { return }
            let sheet = HistoryViewController(model: model, redis: redis) { [weak self] sql in
                guard let self else { return }
                model.sql = sql; editor.text = sql
                editor.selectedRange = NSRange(location: (sql as NSString).length, length: 0)
                run.isEnabled = !sql.allSatisfy(\.isWhitespace)
            }
            topPresenter.present(sheet, animated: true)
        }
    }

    // MARK: Table

    private func tapped(row: Int, column: Int) {
        guard model.showingTable, let state = model.table, row < state.rowCount else { return }
        if state.selecting {
            if state.selected.remove(row) == nil { state.selected.insert(row) }
            state.changed(); model.tableChanged()
            return
        }
        showCell(row: row, column: column)
    }

    private func showCell(row: Int, column: Int) {
        guard let state = model.table, let page = state.page, page.columns.indices.contains(column) else { return }
        topPresenter.present(CellEditorViewController(model: model, state: state, row: row, column: column), animated: true)
    }

    private func sort(by column: Int) {
        guard model.showingTable, let state = model.table, let page = state.page, page.columns.indices.contains(column) else { return }
        guard !state.dirty else { state.message = (pendingRefreshError, true); model.tableChanged(); return }
        let name = page.columns[column].name
        let current = state.effectiveOrder
        state.order = (name, current?.column == name ? !(current?.descending ?? false) : false)
        state.pageIndex = 0
        model.loadTable()
    }

    private func addRow() {
        guard model.canAddRows, let state = model.table, let row = state.addRow() else { return }
        state.selecting = false; state.selected = []
        model.tableChanged()
        DispatchQueue.main.async { [weak self] in self?.grid.scrollToRow(row) }
    }

    private func toggleSelecting() {
        guard let state = model.table else { return }
        state.selecting.toggle(); state.selected = []
        state.changed(); model.tableChanged()
    }

    private func deleteSelectedRows() {
        guard model.tableEditable, let state = model.table, !state.selected.isEmpty else { return }
        state.toggleDelete(state.selected.sorted())
        model.tableChanged()
    }

    private func copySelectedRows() {
        guard let state = model.table else { return }
        copy(state.selected.sorted(), which: "selected")
    }

    /// Copies rows as CSV with headers, leaving out rows staged for deletion.
    /// The clipboard stays on this phone.
    private func copy(_ rows: [Int], which: String) {
        guard let state = model.table, let page = state.page else { return }
        let rows = rows.filter { state.pendingRow($0)?.deleted != true }
        guard !rows.isEmpty else { return }
        switch Helpers.csv(columns: page.columns.map(\.name), rows: rows.map(state.values)) {
        case .success(let csv):
            UIPasteboard.general.setItems([[UTType.utf8PlainText.identifier: csv]], options: [.localOnly: true])
            state.message = ("Copied \(formatCount(rows.count)) \(which) \(rows.count == 1 ? "row" : "rows") as CSV.", false)
        case .failure(let error):
            state.message = (error.localizedDescription, true)
        }
        model.tableChanged()
    }

    private func moreMenu() -> [UIMenuElement] {
        guard let state = model.table, state.page != nil else { return [] }
        let visible = Array(0..<(state.page?.rows.count ?? 0))
        let total = state.page?.total.map { " (\(formatCount($0)))" } ?? ""
        return [
            UIAction(title: "Copy page as CSV", image: UIImage(systemName: "doc.on.doc")) { [weak self] _ in self?.copy(visible, which: "visible") },
            UIAction(title: "Export all rows\(total)", image: UIImage(systemName: "square.and.arrow.up")) { [weak self] _ in self?.export() },
        ]
    }

    /// Exports every row matching the filters to CSV and opens the share sheet.
    private func export() {
        guard let state = model.table, let page = state.page else { return }
        let go = { [weak self] in
            self?.model.exportTable { [weak self] url in self?.share(url) }
        }
        guard let total = page.total, total > 100_000 else { go(); return }
        let alert = UIAlertController(title: "Export a large table?", message: "This export contains \(formatCount(total)) rows and may take a while.", preferredStyle: .alert)
        alert.addAction(UIAlertAction(title: "Export", style: .default) { _ in go() })
        alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        topPresenter.present(alert, animated: true)
    }

    private func share(_ url: URL) {
        let sheet = UIActivityViewController(activityItems: [url], applicationActivities: nil)
        sheet.completionWithItemsHandler = { _, _, _, _ in AppModel.removeExports() }
        if let popover = sheet.popoverPresentationController { popover.sourceView = moreButton; popover.sourceRect = moreButton.bounds }
        topPresenter.present(sheet, animated: true)
    }

    private func showFilters() {
        guard let state = model.table, state.page != nil else { return }
        guard !state.dirty else { state.message = (pendingRefreshError, true); model.tableChanged(); return }
        topPresenter.present(FiltersViewController(model: model, state: state), animated: true)
    }

    private func showReview() {
        guard let state = model.table, state.dirty else { return }
        topPresenter.present(ReviewChangesViewController(model: model, state: state), animated: true)
    }

    /// Long-press actions for one row, like the desktop grid's context menu.
    private func rowMenu(_ row: Int) -> UIMenu? {
        guard model.showingTable, let state = model.table, let page = state.page, row < state.rowCount else { return nil }
        let editable = page.columns.indices.contains { state.canEdit(row: row, column: $0, readOnly: model.readOnly) }
        let values = UIMenu(title: editable ? "Edit value" : "View value", image: UIImage(systemName: editable ? "pencil" : "eye"),
                            children: page.columns.enumerated().map { index, column in
            UIAction(title: column.name) { [weak self] _ in self?.showCell(row: row, column: index) }
        })
        var items: [UIMenuElement] = [values]
        let pending = state.pendingRow(row)
        if pending?.inserted == true {
            items.append(UIAction(title: "Remove new row", image: UIImage(systemName: "trash"), attributes: .destructive) { [weak self] _ in
                state.discard(row); self?.model.tableChanged()
            })
        } else if pending?.deleted == true {
            items.append(UIAction(title: "Undo delete", image: UIImage(systemName: "arrow.uturn.backward")) { [weak self] _ in
                state.discard(row); self?.model.tableChanged()
            })
        } else {
            if pending != nil {
                items.append(UIAction(title: "Discard edit", image: UIImage(systemName: "arrow.uturn.backward")) { [weak self] _ in
                    state.discard(row); self?.model.tableChanged()
                })
            }
            if model.tableEditable {
                items.append(UIAction(title: "Delete row", image: UIImage(systemName: "trash"), attributes: .destructive) { [weak self] _ in
                    state.toggleDelete([row]); self?.model.tableChanged()
                })
            }
        }
        if pending?.deleted != true {
            items.append(UIAction(title: "Copy row as CSV", image: UIImage(systemName: "doc.on.doc")) { [weak self] _ in self?.copy([row], which: "selected") })
        }
        return UIMenu(children: items)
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
            selectedSchema: model.table?.schema,
            selectedTable: model.table?.table,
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
            let selected = model.showingTable && model.table?.schema == schema && model.table?.table == table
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

/// A row's staged state, with the desktop's colors: modified edits, danger
/// deletes, success new rows.
enum RowMark { case none, modified, deleted, inserted }

struct GridRowContent {
    var values: [Any]
    var mark = RowMark.none
    /// Columns whose staged value differs from the loaded one.
    var modified: Set<Int> = []
    var selected = false
    /// Columns whose NULL inserts the column's default (new rows).
    var defaults: Set<Int> = []
}

/// What the grid shows. A new `key` is a new result or page and scrolls back
/// to the top; a new `revision` redraws the same rows.
struct GridSource {
    var key = UUID()
    var revision = 0
    var columns: [String] = []
    var rightAligned: [Bool] = []
    var sort: (column: Int, descending: Bool)?
    var count = 0
    var row: (Int) -> GridRowContent = { _ in GridRowContent(values: []) }
    var emptyTitle = "No results", emptyDetail = "Run a query or choose a table."
}

/// The result grid: a fixed header row over vertically scrolling rows, both
/// inside one horizontal scroll view. Only visible rows have views.
final class GridView: UIView, UIContextMenuInteractionDelegate {
    static let columnWidth: CGFloat = 166, rowHeight: CGFloat = 32
    /// A tap on a cell (row, column), a tap on a column header, and a row's long-press menu.
    var onTap: ((Int, Int) -> Void)?
    var onHeaderTap: ((Int) -> Void)?
    var menu: ((Int) -> UIMenu?)?
    private let horizontal = UIScrollView()
    private let content = UIView()
    private let header = UIStackView()
    private let rows = RowsView()
    private let emptyTitle = label("No results"), emptyDetail = label("", size: 11, color: Graphite.faint)
    private lazy var empty = vstack([symbol("tablecells"), emptyTitle, emptyDetail], spacing: 10, alignment: .center)
    private var width: NSLayoutConstraint!
    private var columns: [String] = []
    private var headerTitles: [String] = []
    private var shown: (key: UUID, revision: Int)?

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
        header.addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(headerTapped(_:))))
        rows.accessibilityIdentifier = "results-rows"; rows.alwaysBounceVertical = true
        rows.addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(rowsTapped(_:))))
        rows.addInteraction(UIContextMenuInteraction(delegate: self))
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

    func show(_ source: GridSource) {
        if let shown, shown.key == source.key, shown.revision == source.revision { return }
        shown = (source.key, source.revision)
        empty.isHidden = !source.columns.isEmpty; horizontal.isHidden = source.columns.isEmpty
        emptyTitle.text = source.emptyTitle; emptyDetail.text = source.emptyDetail
        let titles = source.columns.enumerated().map { index, name in
            source.sort?.column == index ? "\(name) \(source.sort?.descending == true ? "↓" : "↑")" : name
        }
        if titles != headerTitles {
            headerTitles = titles
            header.arrangedSubviews.forEach { $0.removeFromSuperview() }
            for (index, title) in titles.enumerated() {
                let cell = label(title, size: 11, bold: true)
                cell.accessibilityIdentifier = "result-column-\(index)"
                if let sort = source.sort, sort.column == index {
                    cell.accessibilityLabel = "\(source.columns[index]), sorted \(sort.descending ? "descending" : "ascending")"
                }
                header.addArrangedSubview(cell.padded(.init(top: 0, left: 8, bottom: 0, right: 8)).size(Self.columnWidth, nil))
            }
            width.constant = CGFloat(titles.count) * Self.columnWidth
        }
        if columns != source.columns { columns = source.columns; horizontal.contentOffset.x = 0 }
        rows.show(source)
    }

    func scrollToRow(_ row: Int) { rows.scrollTo(row) }

    @objc private func rowsTapped(_ gesture: UITapGestureRecognizer) {
        let point = gesture.location(in: rows)
        let row = Int(point.y / Self.rowHeight), column = Int(point.x / Self.columnWidth)
        guard point.y >= 0, row < rows.source.count, column < columns.count else { return }
        onTap?(row, column)
    }

    @objc private func headerTapped(_ gesture: UITapGestureRecognizer) {
        let column = Int(gesture.location(in: header).x / Self.columnWidth)
        guard column >= 0, column < columns.count else { return }
        onHeaderTap?(column)
    }

    func contextMenuInteraction(_ interaction: UIContextMenuInteraction, configurationForMenuAtLocation location: CGPoint) -> UIContextMenuConfiguration? {
        let row = Int(location.y / Self.rowHeight)
        guard location.y >= 0, row < rows.source.count, let menu = menu?(row) else { return nil }
        return UIContextMenuConfiguration(identifier: NSNumber(value: row), previewProvider: nil) { _ in menu }
    }

    func contextMenuInteraction(_ interaction: UIContextMenuInteraction, configuration: UIContextMenuConfiguration,
                                highlightPreviewForItemWithIdentifier identifier: any NSCopying) -> UITargetedPreview? {
        guard let row = (identifier as? NSNumber)?.intValue, let view = rows.rowView(row) else { return nil }
        let parameters = UIPreviewParameters(); parameters.backgroundColor = Graphite.bg
        return UITargetedPreview(view: view, parameters: parameters)
    }
}

final class RowsView: UIScrollView {
    private(set) var source = GridSource()
    private var shownKey: UUID?
    private var visible: [Int: RowView] = [:]
    private var pool: [RowView] = []
    private var recycleBuffer: [Int] = []

    func show(_ source: GridSource) {
        let reset = shownKey != source.key
        shownKey = source.key
        self.source = source
        for view in visible.values {
            view.prepareForReuse()
            view.removeFromSuperview()
            if source.count > 0 { pool.append(view) }
        }
        visible = [:]
        if source.count == 0 { pool.removeAll() }
        contentSize = CGSize(width: 1, height: CGFloat(source.count) * GridView.rowHeight)
        let maxY = max(-adjustedContentInset.top, contentSize.height + adjustedContentInset.bottom - bounds.height)
        if reset || contentOffset.y > maxY { contentOffset.y = reset ? -adjustedContentInset.top : maxY }
        setNeedsLayout()
    }

    func rowView(_ row: Int) -> RowView? { visible[row] }

    func scrollTo(_ row: Int) {
        scrollRectToVisible(CGRect(x: 0, y: CGFloat(row) * GridView.rowHeight, width: 1, height: GridView.rowHeight), animated: true)
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard source.count > 0 else { return }
        let first = max(0, Int(contentOffset.y / GridView.rowHeight) - 2)
        let last = min(source.count - 1, Int((contentOffset.y + bounds.height) / GridView.rowHeight) + 2)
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
            view.configure(index: index, content: source.row(index), columns: source.columns, rightAligned: source.rightAligned)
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

/// A grid cell: a label inset from the column edges, so a staged edit's
/// fill covers the whole cell.
final class GridCell: UILabel {
    override func drawText(in rect: CGRect) { super.drawText(in: rect.inset(by: .init(top: 0, left: 8, bottom: 0, right: 8))) }
}

/// One result row: one label per column, read by VoiceOver as a single element.
final class RowView: UIView {
    private let separator = UIView(), edge = UIView()
    private var cells: [GridCell] = []
    private var rowIndex = 0
    private var content = GridRowContent(values: [])
    private var rowColumns: [String] = []
    override init(frame: CGRect) {
        super.init(frame: frame)
        isAccessibilityElement = true
        separator.backgroundColor = Graphite.hairline
        addSubview(separator); addSubview(edge)
    }
    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() {
        super.layoutSubviews()
        separator.frame = CGRect(x: 0, y: bounds.height - 0.5, width: bounds.width, height: 0.5)
        edge.frame = CGRect(x: 0, y: 0, width: 2, height: bounds.height)
    }

    func prepareForReuse() {
        content = GridRowContent(values: [])
        rowColumns = []
        for cell in cells { cell.text = nil }
    }

    override var accessibilityLabel: String? {
        get {
            var parts: [String] = ["Row \(rowIndex + 1)"]
            switch content.mark {
            case .none: break
            case .modified: parts.append("edited")
            case .deleted: parts.append("staged for deletion")
            case .inserted: parts.append("new row")
            }
            for (offset, column) in rowColumns.enumerated() {
                parts.append("\(column): \(offset < content.values.count ? cellText(content.values[offset]) : "")")
            }
            return parts.joined(separator: ", ")
        }
        set { super.accessibilityLabel = newValue }
    }

    func configure(index: Int, content: GridRowContent, columns: [String], rightAligned: [Bool]) {
        rowIndex = index
        self.content = content
        rowColumns = columns
        accessibilityTraits = content.selected ? .selected : .none
        switch content.mark {
        case .none: backgroundColor = .clear; edge.backgroundColor = .clear
        case .modified: backgroundColor = Graphite.modifiedRowSoft; edge.backgroundColor = Graphite.modified
        case .deleted: backgroundColor = Graphite.dangerSoft; edge.backgroundColor = Graphite.danger
        case .inserted: backgroundColor = Graphite.successSoft; edge.backgroundColor = Graphite.success
        }
        if content.selected { backgroundColor = Graphite.selection }
        while cells.count < columns.count {
            let cell = GridCell(); cell.font = Graphite.font(12)
            cell.frame = CGRect(x: CGFloat(cells.count) * GridView.columnWidth, y: 0, width: GridView.columnWidth, height: GridView.rowHeight)
            insertSubview(cell, belowSubview: separator); cells.append(cell)
        }
        // Trim excess hidden labels when a narrow result replaces a much wider one.
        if cells.count > max(columns.count * 2, 16) {
            while cells.count > columns.count { cells.removeLast().removeFromSuperview() }
        }
        for (column, cell) in cells.enumerated() {
            cell.isHidden = column >= columns.count
            guard column < columns.count else { cell.text = nil; continue }
            let value: Any? = column < content.values.count ? content.values[column] : nil
            let isNull = value is NSNull
            let modified = content.mark == .modified && content.modified.contains(column)
            cell.backgroundColor = modified ? Graphite.modifiedSoft : .clear
            let text = isNull && content.defaults.contains(column) ? "DEFAULT" : value.map(cellText) ?? ""
            let color = content.mark == .deleted ? Graphite.danger : isNull ? Graphite.faint
                : modified || content.mark == .inserted ? Graphite.textStrong : Graphite.text
            // Always set every attribute: a reused label keeps a deleted row's strikethrough otherwise.
            let paragraph = NSMutableParagraphStyle()
            paragraph.alignment = column < rightAligned.count && rightAligned[column] ? .right : .left
            paragraph.lineBreakMode = .byTruncatingTail
            cell.attributedText = NSAttributedString(string: text, attributes: [
                .font: Graphite.font(12), .foregroundColor: color, .paragraphStyle: paragraph,
                .strikethroughStyle: content.mark == .deleted ? NSUnderlineStyle.single.rawValue : 0,
            ])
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
