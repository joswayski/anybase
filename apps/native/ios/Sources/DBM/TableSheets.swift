import UIKit
import UniformTypeIdentifiers

/// A sheet with the connection form's chrome: a title bar with a close
/// button, scrolling content, and an optional action bar above the keyboard.
@MainActor
class GraphiteSheet: UIViewController {
    let model: AppModel
    let stack = vstack([], spacing: 14)
    private let titleText: String, subtitleText: String?
    private let actionBar = UIView()
    private let actions = hstack([], spacing: 8)
    private var renderer: ModelRenderer?

    /// `resizable` sheets open at half height and can grow, for short content.
    init(model: AppModel, title: String, subtitle: String? = nil, resizable: Bool = false) {
        self.model = model; titleText = title; subtitleText = subtitle
        super.init(nibName: nil, bundle: nil)
        sheetPresentationController?.detents = resizable ? [.medium(), .large()] : [.large()]
        sheetPresentationController?.prefersGrabberVisible = resizable
    }
    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        view.backgroundColor = Graphite.bg
        let close = button(nil, image: "xmark", size: 15) { [weak self] in self?.dismiss(animated: true) }
        close.accessibilityLabel = "Close"; close.accessibilityIdentifier = "close-sheet"; close.size(44, 44)
        let title = label(titleText, size: 17, bold: true); title.lineBreakMode = .byTruncatingMiddle
        title.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        var titles: [UIView] = [title]
        if let subtitleText {
            let subtitle = label(subtitleText, size: 11, color: Graphite.faint); subtitle.lineBreakMode = .byTruncatingMiddle
            subtitle.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            titles.append(subtitle)
        }
        let header = hstack([vstack(titles, spacing: 2, alignment: .leading), spacer(), close])
            .padded(.init(top: 0, left: 16, bottom: 0, right: 8))
        header.backgroundColor = Graphite.chrome; header.size(nil, 60); header.bottomBorder()

        let scroll = UIScrollView(); scroll.alwaysBounceVertical = true; scroll.keyboardDismissMode = .interactive
        scroll.addSubview(stack); stack.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor, constant: 16),
            stack.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor, constant: -16),
            stack.leadingAnchor.constraint(equalTo: scroll.frameLayoutGuide.leadingAnchor, constant: 16),
            stack.trailingAnchor.constraint(equalTo: scroll.frameLayoutGuide.trailingAnchor, constant: -16),
        ])
        actionBar.addSubview(actions); actions.pin(to: actionBar, insets: .init(top: 12, left: 12, bottom: 12, right: 12))
        actionBar.backgroundColor = Graphite.chrome; actionBar.topBorder(); actionBar.isHidden = true

        let column = vstack([header, scroll, actionBar])
        view.addSubview(column); column.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            column.topAnchor.constraint(equalTo: view.topAnchor),
            column.leadingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.leadingAnchor),
            column.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor),
            column.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor),
        ])
        view.keyboardLayoutGuide.usesBottomSafeArea = true
        renderer = ModelRenderer(model) { [weak self] in self?.modelChanged() }
    }

    func setActions(_ views: [UIView]) {
        actions.arrangedSubviews.forEach { $0.removeFromSuperview() }
        views.forEach(actions.addArrangedSubview)
        actionBar.isHidden = views.isEmpty
    }

    /// Blocks input while a request runs; subclasses redraw here too.
    func modelChanged() {
        view.isUserInteractionEnabled = !model.loading
        isModalInPresentation = model.loading
    }

    func caption(_ text: String) -> UILabel { label(text, size: 11, color: Graphite.muted) }
}

// MARK: - Cell

/// One cell's value: editable on writable connections (staged with
/// `parseCell`, as the desktop grid does), otherwise shown read-only.
final class CellEditorViewController: GraphiteSheet, UITextViewDelegate {
    private let state: TableState
    private let row: Int, column: Int
    private let pageID: UUID?
    private let text = UITextView()
    private let placeholder = label(size: 13, color: Graphite.faint)
    private var editable = false

    init(model: AppModel, state: TableState, row: Int, column: Int) {
        self.state = state; self.row = row; self.column = column; pageID = state.page?.id
        let columnInfo = state.page?.columns[column]
        let key = state.isPrimaryKey(column) ? " · primary key" : ""
        super.init(model: model, title: columnInfo?.name ?? "", subtitle: "\(columnInfo?.dataType ?? "")\(key)", resizable: true)
    }
    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        guard let page = state.page, page.columns.indices.contains(column) else { return }
        let info = page.columns[column]
        let current = state.value(row: row, column: column)
        let original = state.original(row: row, column: column)
        let pending = state.pendingRow(row)
        let large = largeValueSize(current)
        editable = state.canEdit(row: row, column: column, readOnly: model.readOnly) && large == nil

        var notes: [(String, UIColor)] = []
        if let large {
            notes.append(("This \(large) value is too large to edit here; update it with a query.", Graphite.faint))
        } else if !editable {
            let reason = model.readOnly ? "Read-only connection" : state.isPrimaryKey(column) && pending?.inserted != true ? "Primary key"
                : pending?.deleted == true ? "Staged for deletion" : page.primaryKey.isEmpty ? "Tables without a primary key can't be edited" : ""
            if !reason.isEmpty { notes.append((reason, Graphite.faint)) }
        }
        if pending?.inserted != true, pending?.deleted != true, !jsonValuesEqual(current, original) {
            notes.append(("Was \(display(original))", Graphite.modified))
        }
        if pending?.inserted == true, editable {
            notes.append((info.hasDefault ? "Leave empty to use the column's default." : "Leave empty for NULL.", Graphite.faint))
        }
        for (note, color) in notes {
            let line = label(note, size: 11, color: color); line.numberOfLines = 0
            line.accessibilityIdentifier = "cell-note"
            stack.addArrangedSubview(line)
        }

        text.font = Graphite.font(13); text.textColor = editable ? Graphite.text : Graphite.secondary; text.tintColor = Graphite.accent
        text.backgroundColor = Graphite.control; text.layer.cornerRadius = 6; text.layer.borderWidth = 1
        text.layer.borderColor = (pending?.edited == true && pending?.changes.indices.contains(column) == true && !jsonValuesEqual(current, original)
            ? Graphite.modified.withAlphaComponent(0.45) : Graphite.borderStrong).cgColor
        text.textContainerInset = .init(top: 9, left: 6, bottom: 9, right: 6)
        text.autocorrectionType = .no; text.autocapitalizationType = .none; text.spellCheckingType = .no
        text.smartQuotesType = .no; text.smartDashesType = .no; text.smartInsertDeleteType = .no
        text.isEditable = editable; text.delegate = self
        text.accessibilityIdentifier = "cell-value"; text.accessibilityLabel = info.name
        if let large, let value = current as? String {
            text.text = String(value.prefix(2000)) + "…"
            text.accessibilityValue = "\(large) value"
        } else {
            text.text = Helpers.editableText(current)
        }
        text.heightAnchor.constraint(greaterThanOrEqualToConstant: 120).isActive = true
        text.isScrollEnabled = false
        placeholder.text = current is NSNull ? (pending?.inserted == true && info.hasDefault ? "DEFAULT" : "NULL") : ""
        text.addSubview(placeholder); placeholder.translatesAutoresizingMaskIntoConstraints = false
        placeholder.leadingAnchor.constraint(equalTo: text.leadingAnchor, constant: 11).isActive = true
        placeholder.topAnchor.constraint(equalTo: text.topAnchor, constant: 9).isActive = true
        placeholder.isHidden = !text.text.isEmpty
        stack.addArrangedSubview(text)

        if editable {
            var views: [UIView] = []
            if info.nullable && !(current is NSNull) {
                let setNull = button("Set NULL", style: .secondary, height: 40) { [weak self] in self?.stage("") }
                setNull.accessibilityIdentifier = "set-null"
                views.append(setNull)
            }
            let cancel = button("Cancel", style: .secondary, height: 40) { [weak self] in self?.dismiss(animated: true) }
            let done = button("Stage change", style: .primary, height: 40) { [weak self] in self?.stage(self?.text.text ?? "") }
            done.accessibilityIdentifier = "stage-change"
            setActions(views + [spacer(), cancel, done])
        } else {
            let copy = button("Copy value", image: "doc.on.doc", style: .secondary, height: 40) { [weak self] in
                guard let self else { return }
                UIPasteboard.general.setItems([[UTType.utf8PlainText.identifier: Helpers.editableText(current)]], options: [.localOnly: true])
                dismiss(animated: true)
            }
            let done = button("Done", style: .primary, height: 40) { [weak self] in self?.dismiss(animated: true) }
            setActions([copy, spacer(), done])
        }
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        if editable { text.becomeFirstResponder(); text.selectAll(nil) }
    }

    func textViewDidChange(_ textView: UITextView) { placeholder.isHidden = !textView.text.isEmpty }

    private func stage(_ value: String) {
        // The page may have been replaced while the sheet was open.
        guard model.table === state, state.page?.id == pageID else { dismiss(animated: true); return }
        if state.stage(row: row, column: column, text: value) { model.tableChanged() }
        dismiss(animated: true)
    }
}

// MARK: - Review

/// Every staged change before it is written: each edit's before and after
/// with the changed characters marked (`inlineDiff`), deletes, and new rows.
/// Mirrors the desktop change preview.
final class ReviewChangesViewController: GraphiteSheet {
    private let state: TableState
    private var shownRevision = -1
    private var apply: UIButton!

    init(model: AppModel, state: TableState) {
        self.state = state
        super.init(model: model, title: "Review changes", subtitle: "\(state.schema).\(state.table)")
    }
    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        let discard = button("Discard all", style: .secondary, height: 40) { [weak self] in
            self?.state.discardAll(); self?.model.tableChanged(); self?.dismiss(animated: true)
        }
        discard.accessibilityIdentifier = "discard-all"
        apply = button("Apply", style: .primary, height: 40) { [weak self] in
            guard let self else { return }
            model.applyChanges { [weak self] ok in if ok { self?.dismiss(animated: true) } }
        }
        apply.accessibilityIdentifier = "apply-changes"
        setActions([discard, spacer(), apply])
        rebuild()
    }

    override func modelChanged() {
        super.modelChanged()
        guard state.revision != shownRevision else { return }
        if !state.dirty && !model.loading { dismiss(animated: true); return }
        rebuild()
    }

    private func rebuild() {
        shownRevision = state.revision
        stack.arrangedSubviews.forEach { $0.removeFromSuperview() }
        guard let page = state.page else { return }
        let count = state.changeCount
        var config = apply.configuration
        config?.attributedTitle = AttributedString("Apply \(count) \(count == 1 ? "change" : "changes")", attributes: AttributeContainer([.font: Graphite.font(12, bold: true)]))
        apply.configuration = config
        let rows = state.pending.keys.sorted() + state.inserts.indices.map { page.rows.count + $0 }
        for (offset, row) in rows.enumerated() {
            guard let pending = state.pendingRow(row) else { continue }
            if offset > 0 {
                let rule = UIView(); rule.backgroundColor = Graphite.border; rule.size(nil, 0.5)
                stack.addArrangedSubview(rule)
            }
            stack.addArrangedSubview(entry(row: row, pending: pending, page: page))
        }
    }

    private func entry(row: Int, pending: PendingRow, page: TablePage) -> UIView {
        let kind: (title: String, color: UIColor, action: String) = pending.inserted ? ("New row", Graphite.success, "Remove")
            : pending.deleted ? ("Delete", Graphite.danger, "Undo delete") : ("Edit", Graphite.modified, "Discard")
        let title = label(kind.title, size: 13, bold: true, color: Graphite.textStrong)
        let key = label(pending.inserted ? "" : state.keySummary(row), size: 11, color: Graphite.muted)
        key.lineBreakMode = .byTruncatingTail; key.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let undo = button(kind.action, style: .secondary, size: 11, height: 30) { [weak self] in
            guard let self else { return }
            state.discard(row); model.tableChanged()
        }
        undo.accessibilityIdentifier = "discard-row-\(row + 1)"
        var parts: [UIView] = [hstack([dot(kind.color, size: 7), title, key, spacer(), undo], spacing: 7)]
        if pending.deleted {
            parts.append(caption("This row will be deleted."))
        } else if pending.inserted {
            let set = page.columns.indices.filter { pending.changes.indices.contains($0) && !(pending.changes[$0] is NSNull) }
            for index in set {
                let name = label(page.columns[index].name, size: 11, color: Graphite.secondary)
                let value = valueBox(prefix: "", changed: display(pending.changes[index]), suffix: "", fill: Graphite.successSoft,
                                     color: Graphite.textStrong, mark: .clear)
                parts.append(vstack([name, value], spacing: 4))
            }
            parts.append(caption(set.isEmpty ? "Every column uses its default." : set.count < page.columns.count ? "Other columns use their defaults." : ""))
        } else {
            for index in page.columns.indices where pending.changes.indices.contains(index) && pending.original.indices.contains(index)
                && !jsonValuesEqual(pending.changes[index], pending.original[index]) {
                parts.append(diff(column: page.columns[index].name, before: display(pending.original[index]), after: display(pending.changes[index])))
            }
        }
        let view = vstack(parts.filter { !(($0 as? UILabel)?.text?.isEmpty ?? false) }, spacing: 10)
        view.accessibilityIdentifier = "review-row-\(row + 1)"
        return view
    }

    /// `.change-diff`: the column, then Before and After with the changed middle marked.
    private func diff(column: String, before: String, after: String) -> UIView {
        let capped = { (text: String) in text.count > 2_000 ? String(text.prefix(2_000)) : text }
        let parts = Helpers.inlineDiff(before: capped(before), after: capped(after))
        let name = label(column, size: 11.5, color: Graphite.secondary)
        let beforeBox = valueBox(prefix: parts.prefix, changed: parts.removed, suffix: parts.suffix, fill: UIColor(hex: "1e1e20"),
                                 color: Graphite.muted, mark: UIColor(hex: "ff6b61").withAlphaComponent(0.22))
        let afterBox = valueBox(prefix: parts.prefix, changed: parts.added, suffix: parts.suffix, fill: Graphite.modifiedSoft,
                                color: Graphite.textStrong, mark: UIColor(hex: "f0b14c").withAlphaComponent(0.32))
        beforeBox.accessibilityLabel = "\(column) before: \(before)"; afterBox.accessibilityLabel = "\(column) after: \(after)"
        return vstack([name, caption("Before"), beforeBox, caption("After"), afterBox], spacing: 4)
    }

    private func valueBox(prefix: String, changed: String, suffix: String, fill: UIColor, color: UIColor, mark: UIColor) -> UIView {
        let font = Graphite.font(12), limit = 600
        let text = NSMutableAttributedString()
        func append(_ part: String, highlight: Bool) {
            guard !part.isEmpty, text.length < limit else { return }
            var attributes: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: color]
            if highlight { attributes[.backgroundColor] = mark }
            text.append(NSAttributedString(string: String(part.prefix(limit - text.length)), attributes: attributes))
        }
        append(prefix, highlight: false); append(changed, highlight: true); append(suffix, highlight: false)
        if prefix.count + changed.count + suffix.count > limit {
            text.append(NSAttributedString(string: "…", attributes: [.font: font, .foregroundColor: Graphite.faint]))
        }
        if text.length == 0 { text.append(NSAttributedString(string: " ", attributes: [.font: font])) }
        let value = UILabel(); value.attributedText = text; value.numberOfLines = 12; value.lineBreakMode = .byCharWrapping
        let box = value.padded(.init(top: 6, left: 8, bottom: 6, right: 8))
        box.backgroundColor = fill; box.layer.cornerRadius = 6
        box.isAccessibilityElement = true
        return box
    }
}

// MARK: - Filters

/// Filters, sort and page size for the open table, as in the desktop filter bar.
final class FiltersViewController: GraphiteSheet, UITextFieldDelegate {
    private let state: TableState
    private var filters: [FilterDraft]
    private var order: (column: String, descending: Bool)?
    private var limit: Int
    private let filterRows = vstack([], spacing: 12)
    private var sortButton: UIButton!
    private let direction = UISegmentedControl(items: ["Ascending", "Descending"])
    private let limitField = GraphiteTextField(placeholder: "200", identifier: "rows-per-page")
    private let stepper = UIStepper()

    init(model: AppModel, state: TableState) {
        self.state = state
        let names = state.page?.columns.map(\.name) ?? []
        filters = state.filters.isEmpty ? names.prefix(1).map { FilterDraft(column: $0) } : state.filters
        order = state.order; limit = state.limit
        super.init(model: model, title: "Filters and sort", subtitle: "\(state.schema).\(state.table)")
    }
    required init?(coder: NSCoder) { fatalError() }

    private var names: [String] { state.page?.columns.map(\.name) ?? [] }

    override func viewDidLoad() {
        super.viewDidLoad()
        let add = button("Add filter", image: "plus", size: 12) { [weak self] in
            guard let self else { return }
            filters.append(FilterDraft(column: names.first ?? "")); rebuildFilters()
        }
        add.accessibilityIdentifier = "add-filter"; add.contentHorizontalAlignment = .leading; add.size(nil, 36)
        let filtersTitle = hstack([label("Filters", size: 13, bold: true), label("All filters must match", size: 11, color: Graphite.faint), spacer()], spacing: 8)
        stack.addArrangedSubview(vstack([filtersTitle, filterRows, add], spacing: 10))

        sortButton = menuButton("", id: "sort-column")
        direction.accessibilityIdentifier = "sort-direction"
        direction.setTitleTextAttributes([.font: Graphite.font(12), .foregroundColor: Graphite.text], for: .normal)
        direction.selectedSegmentTintColor = Graphite.controlActive; direction.backgroundColor = Graphite.control
        direction.addAction(UIAction { [weak self] _ in
            guard let self, let current = effectiveOrder else { return }
            order = (current.column, direction.selectedSegmentIndex == 1)
        }, for: .valueChanged)
        stack.addArrangedSubview(vstack([caption("Sort by"), sortButton, direction], spacing: 6))

        limitField.keyboardType = .numberPad; limitField.text = String(limit); limitField.delegate = self
        limitField.addAction(UIAction { [weak self] _ in
            guard let self else { return }
            limit = min(maxPreviewRows, max(1, Int(limitField.text ?? "") ?? limit)); stepper.value = Double(limit)
        }, for: .editingChanged)
        stepper.minimumValue = 1; stepper.maximumValue = Double(maxPreviewRows); stepper.stepValue = 25; stepper.value = Double(limit)
        stepper.accessibilityLabel = "Rows per page"
        stepper.addAction(UIAction { [weak self] _ in
            guard let self else { return }
            limit = Int(stepper.value); limitField.text = String(limit)
        }, for: .valueChanged)
        limitField.size(90, nil)
        stack.addArrangedSubview(vstack([caption("Rows per page"), hstack([limitField, stepper, spacer()], spacing: 12)], spacing: 6))

        let clear = button("Clear filters", style: .secondary, height: 40) { [weak self] in self?.clear() }
        clear.accessibilityIdentifier = "clear-filters"
        let apply = button("Apply", style: .primary, height: 40) { [weak self] in self?.apply() }
        apply.accessibilityIdentifier = "apply-filters"
        setActions([clear, spacer(), apply])
        rebuildFilters()
        renderSort()
    }

    private var effectiveOrder: (column: String, descending: Bool)? {
        if let order { return order }
        return state.page?.primaryKey.first.map { ($0, false) }
    }

    private func menuButton(_ title: String, id: String) -> UIButton {
        let control = button(title, image: "chevron.up.chevron.down", style: .secondary, height: 36) {}
        var config = control.configuration; config?.imagePlacement = .trailing; control.configuration = config
        control.contentHorizontalAlignment = .fill
        control.showsMenuAsPrimaryAction = true; control.accessibilityIdentifier = id
        return control
    }

    private func setTitle(_ control: UIButton, _ title: String) {
        var config = control.configuration
        config?.attributedTitle = AttributedString(title, attributes: AttributeContainer([.font: Graphite.font(12)]))
        control.configuration = config
    }

    private func renderSort() {
        let current = effectiveOrder
        let primaryKey = state.page?.primaryKey ?? []
        setTitle(sortButton, current.map { primaryKey.contains($0.column) ? "\($0.column) (primary key)" : $0.column } ?? "Choose a sort column")
        sortButton.menu = UIMenu(children: names.map { name in
            UIAction(title: primaryKey.contains(name) ? "\(name) (primary key)" : name, state: current?.column == name ? .on : .off) { [weak self] _ in
                guard let self else { return }
                order = (name, current?.column == name ? current?.descending ?? false : false); renderSort()
            }
        })
        direction.isHidden = current == nil
        direction.selectedSegmentIndex = current?.descending == true ? 1 : 0
    }

    private func rebuildFilters() {
        filterRows.arrangedSubviews.forEach { $0.removeFromSuperview() }
        for (index, filter) in filters.enumerated() {
            let column = menuButton(filter.column, id: "filter-column-\(index)")
            column.menu = UIMenu(children: names.map { name in
                UIAction(title: name, state: name == filter.column ? .on : .off) { [weak self] _ in
                    self?.filters[index].column = name; self?.rebuildFilters()
                }
            })
            let operation = menuButton(filterOperators.first { $0.0 == filter.operatorName }?.1 ?? "Contains", id: "filter-operator-\(index)")
            operation.menu = UIMenu(children: filterOperators.map { name, title in
                UIAction(title: title, state: name == filter.operatorName ? .on : .off) { [weak self] _ in
                    self?.filters[index].operatorName = name; self?.rebuildFilters()
                }
            })
            let remove = button(nil, image: "xmark", size: 13) { [weak self] in
                self?.view.endEditing(true); self?.filters.remove(at: index); self?.rebuildFilters()
            }
            remove.accessibilityLabel = "Remove filter"; remove.size(36, 36)
            var parts: [UIView] = [hstack([column, operation, remove], spacing: 8)]
            column.widthAnchor.constraint(equalTo: operation.widthAnchor).isActive = true
            if filterNeedsValue(filter.operatorName) {
                let value = GraphiteTextField(placeholder: ["in", "notIn"].contains(filter.operatorName) ? "value 1, value 2, …" : "Value",
                                              identifier: "filter-value-\(index)")
                value.text = filter.value; value.returnKeyType = .done; value.delegate = self
                value.addAction(UIAction { [weak self, weak value] _ in self?.filters[index].value = value?.text ?? "" }, for: .editingChanged)
                parts.append(value)
            }
            filterRows.addArrangedSubview(vstack(parts, spacing: 6))
        }
    }

    func textFieldShouldReturn(_ textField: UITextField) -> Bool { apply(); return false }

    private func apply() {
        view.endEditing(true)
        guard model.table === state, !state.dirty else { dismiss(animated: true); return }
        state.filters = filters
        state.applied = filters.compactMap { filter in
            let value = filter.value.trimmingCharacters(in: .whitespaces)
            guard !filter.column.isEmpty, !filterNeedsValue(filter.operatorName) || !value.isEmpty else { return nil }
            return ["column": filter.column, "operator": filter.operatorName,
                    "value": filterNeedsValue(filter.operatorName) ? value as Any : NSNull()]
        }
        state.order = order; state.limit = limit; state.pageIndex = 0
        model.loadTable()
        dismiss(animated: true)
    }

    private func clear() {
        filters = names.prefix(1).map { FilterDraft(column: $0) }
        apply()
    }
}

// MARK: - History

/// The connection's recent statements on this database; picking one puts it in the editor.
final class HistoryViewController: GraphiteSheet {
    private let redis: Bool
    private let onPick: (String) -> Void

    private static let parse: ISO8601DateFormatter = {
        let formatter = ISO8601DateFormatter(); formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]; return formatter
    }()
    private static let parsePlain = ISO8601DateFormatter()
    private static let time: DateFormatter = {
        let formatter = DateFormatter(); formatter.dateStyle = .short; formatter.timeStyle = .medium; return formatter
    }()

    init(model: AppModel, redis: Bool, onPick: @escaping (String) -> Void) {
        self.redis = redis; self.onPick = onPick
        super.init(model: model, title: "History", subtitle: model.database, resizable: true)
    }
    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        stack.spacing = 2
        if model.history.isEmpty {
            let empty = label(redis ? "Run a command to start history." : "Run a query to start history.", size: 12, color: Graphite.faint)
            stack.addArrangedSubview(empty.padded(.init(top: 24, left: 0, bottom: 0, right: 0)))
        }
        for (index, entry) in model.history.enumerated() {
            let sql = entry["sql"] as? String ?? ""
            let success = entry["success"] as? Bool ?? false
            let raw = entry["executedAt"] as? String ?? ""
            let date = Self.parse.date(from: raw) ?? Self.parsePlain.date(from: raw)
            let duration = (entry["durationMs"] as? NSNumber)?.intValue ?? 0
            let preview = label(String(sql.prefix(400)).split(whereSeparator: \.isWhitespace).joined(separator: " "), size: 12, color: Graphite.secondary)
            preview.lineBreakMode = .byTruncatingTail
            let meta = label([date.map(Self.time.string(from:)), "\(formatCount(duration)) ms"].compactMap { $0 }.joined(separator: " · "),
                             size: 11, color: Graphite.faint)
            let content = hstack([symbol(success ? "checkmark.circle" : "exclamationmark.triangle", size: 12, color: success ? Graphite.success : Graphite.danger),
                                  vstack([preview, meta], spacing: 3, alignment: .leading), spacer()], spacing: 10)
            content.isUserInteractionEnabled = false
            let row = UIButton(primaryAction: UIAction { [weak self] _ in self?.onPick(sql); self?.dismiss(animated: true) })
            row.addSubview(content); content.pin(to: row, insets: .init(top: 8, left: 8, bottom: 8, right: 8))
            row.layer.cornerRadius = 6; row.size(nil, 54)
            row.accessibilityLabel = "\(success ? "" : "Failed: ")\(sql)"; row.accessibilityIdentifier = "history-row-\(index + 1)"
            stack.addArrangedSubview(row)
        }
    }
}
