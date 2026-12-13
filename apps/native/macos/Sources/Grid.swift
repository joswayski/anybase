import AppKit

/// Column header: key glyph, name, type in faint mono, sort indicator.
final class GridHeaderCell: NSTableHeaderCell {
    enum HoverPart { case none, sort, collapse }

    var primaryKey = false
    // NSCell copying can bit-copy Swift stored properties without retaining
    // their storage (swiftlang/swift#47333). AppKit copies headers for the
    // filler area, so a stored String here can over-release column metadata.
    // Keep ownership in NSCell's Objective-C-managed storage instead.
    var dataType: String {
        get { representedObject as? String ?? "" }
        set { representedObject = newValue }
    }
    var sort: Bool?
    var rightAligned = false
    var collapsed = false
    /// Table grids sort and collapse from the header; result grids do not.
    var interactive = false
    var hoverPart = HoverPart.none
    /// `.column-action-target` / `.column-action-dimmed` while a collapse or
    /// expand control is hovered.
    var actionTarget = false
    var dimmed = false

    static let collapseWidth: CGFloat = 24
    private static let actionTargetFill = NSColor(hex: 0x232a36)
    private static let dividerColor = NSColor(hex: 0x242427)
    private static let sortHoverFill = NSColor(white: 1, alpha: 0.03)
    private static let sortIndicatorHover = NSColor(hex: 0x5c5c62)
    private static let sortIndicatorHoverDimmed = NSColor(hex: 0x5c5c62).withAlphaComponent(0.38)
    private static let dataTypeColor = NSColor(hex: 0x6f6f76)
    private static let dataTypeDimmed = NSColor(hex: 0x6f6f76).withAlphaComponent(0.38)
    private static let textDimmed = Graphite.text.withAlphaComponent(0.38)
    private static let textStrongDimmed = Graphite.textStrong.withAlphaComponent(0.38)
    private static let faintDimmed = Graphite.faint.withAlphaComponent(0.38)
    private static let modifiedDimmed = Graphite.modified.withAlphaComponent(0.38)
    private static let accentTextDimmed = Graphite.accentText.withAlphaComponent(0.38)

    private static let collapsedAttrs: [NSAttributedString.Key: Any] = [
        .font: Graphite.ui(9.5, .medium), .foregroundColor: Graphite.faint, .paragraphStyle: Graphite.truncateCenter,
    ]
    private static let collapsedDimmedAttrs: [NSAttributedString.Key: Any] = [
        .font: Graphite.ui(9.5, .medium), .foregroundColor: faintDimmed, .paragraphStyle: Graphite.truncateCenter,
    ]
    private static let nameAttrs: [NSAttributedString.Key: Any] = [
        .font: Graphite.ui(12, .medium), .foregroundColor: Graphite.text,
    ]
    private static let nameDimmedAttrs: [NSAttributedString.Key: Any] = [
        .font: Graphite.ui(12, .medium), .foregroundColor: textDimmed,
    ]
    private static let nameStrongAttrs: [NSAttributedString.Key: Any] = [
        .font: Graphite.ui(12, .medium), .foregroundColor: Graphite.textStrong,
    ]
    private static let nameStrongDimmedAttrs: [NSAttributedString.Key: Any] = [
        .font: Graphite.ui(12, .medium), .foregroundColor: textStrongDimmed,
    ]
    private static let typeAttrs: [NSAttributedString.Key: Any] = [
        .font: Graphite.mono(11), .foregroundColor: dataTypeColor,
    ]
    private static let typeDimmedAttrs: [NSAttributedString.Key: Any] = [
        .font: Graphite.mono(11), .foregroundColor: dataTypeDimmed,
    ]

    override func copy(with zone: NSZone? = nil) -> Any {
        let cell = super.copy(with: zone) as! GridHeaderCell
        // NSCell intentionally clears representedObject in its copy.
        cell.representedObject = representedObject
        return cell
    }

    static func collapseButtonRect(in header: NSRect) -> NSRect {
        NSRect(x: header.maxX - collapseWidth - 4, y: header.midY - collapseWidth / 2,
               width: collapseWidth, height: collapseWidth)
    }

    override func draw(withFrame cellFrame: NSRect, in controlView: NSView) {
        (actionTarget ? Self.actionTargetFill : Graphite.gridHeader).setFill()
        cellFrame.fill()
        Graphite.border.setFill()
        NSRect(x: cellFrame.minX, y: cellFrame.maxY - 1, width: cellFrame.width, height: 1).fill()
        // The header view also draws its filler past the last column with a
        // copy of this cell; that area stays blank.
        guard !stringValue.isEmpty else { return }
        // `.data-grid th { border-right: 1px solid #242427 }`
        Self.dividerColor.setFill()
        NSRect(x: cellFrame.maxX - 1, y: cellFrame.minY, width: 1, height: cellFrame.height).fill()
        if collapsed {
            if hoverPart != .none {
                Graphite.controlHover.setFill()
                cellFrame.fill()
            }
            let expandColor = hoverPart != .none
                ? (dimmed ? Self.textDimmed : Graphite.text)
                : (dimmed ? Self.faintDimmed : Graphite.faint)
            Icon.expand.draw(in: NSRect(x: cellFrame.midX - 6, y: cellFrame.minY + 5, width: 12, height: 12),
                             color: expandColor)
            (stringValue as NSString).draw(
                with: NSRect(x: cellFrame.minX + 4, y: cellFrame.minY + 19, width: cellFrame.width - 8, height: 12),
                options: [.usesLineFragmentOrigin, .truncatesLastVisibleLine],
                attributes: dimmed ? Self.collapsedDimmedAttrs : Self.collapsedAttrs
            )
            return
        }
        let midY = cellFrame.midY
        // Result tables right-align numeric headers (`th.numeric-cell`).
        if !interactive, rightAligned, dataType.isEmpty, !primaryKey, sort == nil {
            let text = stringValue as NSString
            let titleSize = text.size(withAttributes: Self.nameAttrs)
            let width = min(titleSize.width, cellFrame.width - 20)
            text.draw(with: NSRect(x: cellFrame.maxX - 10 - width, y: midY - titleSize.height / 2, width: width, height: titleSize.height),
                      options: [.truncatesLastVisibleLine, .usesLineFragmentOrigin],
                      attributes: Self.nameAttrs)
            return
        }
        let button = Self.collapseButtonRect(in: cellFrame)
        let sortRight = interactive ? button.minX - 4 : cellFrame.maxX
        let sortArea = NSRect(x: cellFrame.minX, y: cellFrame.minY, width: sortRight - cellFrame.minX, height: cellFrame.height - 1)
        if interactive, hoverPart == .sort {
            Self.sortHoverFill.setFill()
            sortArea.fill()
        }
        if interactive, hoverPart != .none {
            if hoverPart == .collapse {
                Graphite.controlHover.setFill()
                NSBezierPath(roundedRect: button, xRadius: 6, yRadius: 6).fill()
            }
            Icon.collapse.draw(in: NSRect(x: button.midX - 6, y: midY - 6, width: 12, height: 12),
                               color: hoverPart == .collapse ? Graphite.text : Graphite.faint)
        }
        // The sort indicator sits at the sort area's right edge.
        var indicator: Icon?
        var indicatorColor = dimmed ? Self.accentTextDimmed : Graphite.accentText
        if let sort {
            indicator = sort ? .arrowDown : .arrowUp
        } else if interactive, hoverPart == .sort {
            indicator = .sort
            indicatorColor = dimmed ? Self.sortIndicatorHoverDimmed : Self.sortIndicatorHover
        }
        let indicatorWidth: CGFloat = indicator == nil ? 0 : 17
        if let indicator {
            indicator.draw(in: NSRect(x: sortArea.maxX - 4 - 11, y: midY - 5.5, width: 11, height: 11),
                           color: indicatorColor)
        }
        var x = cellFrame.minX + 10
        if primaryKey {
            Icon.key.draw(in: NSRect(x: x, y: midY - 5.5, width: 11, height: 11),
                          color: dimmed ? Self.modifiedDimmed : Graphite.modified)
            x += 16
        }
        let strongName = sort != nil || actionTarget
        let currentNameAttrs = strongName
            ? (dimmed ? Self.nameStrongDimmedAttrs : Self.nameStrongAttrs)
            : (dimmed ? Self.nameDimmedAttrs : Self.nameAttrs)
        let nameText = stringValue as NSString
        let limit = sortArea.maxX - 4 - indicatorWidth
        let nameSize = nameText.size(withAttributes: currentNameAttrs)
        let nameWidth = max(0, min(nameSize.width, limit - x))
        let options: NSString.DrawingOptions = [.truncatesLastVisibleLine, .usesLineFragmentOrigin]
        nameText.draw(with: NSRect(x: x, y: midY - nameSize.height / 2, width: nameWidth, height: nameSize.height),
                      options: options, attributes: currentNameAttrs)
        x += nameWidth + 5
        if !dataType.isEmpty, limit - x > 12 {
            let currentTypeAttrs = dimmed ? Self.typeDimmedAttrs : Self.typeAttrs
            let typeText = dataType as NSString
            let typeSize = typeText.size(withAttributes: currentTypeAttrs)
            let width = min(typeSize.width, limit - x)
            typeText.draw(with: NSRect(x: x, y: midY - typeSize.height / 2, width: width, height: typeSize.height),
                          options: options, attributes: currentTypeAttrs)
        }
    }

    override func drawSortIndicator(withFrame cellFrame: NSRect, in controlView: NSView, ascending: Bool, priority: Int) {}
}

final class GridHeaderView: NSTableHeaderView {
    /// Set for table grids: headers sort on click and collapse from a
    /// button that appears on hover.
    var onToggleColumn: ((Int) -> Void)?
    /// The column whose collapse or expand control is hovered, or nil.
    var onColumnAction: ((Int?) -> Void)?
    private var hovered = (column: -1, part: GridHeaderCell.HoverPart.none)
    private var tracking: NSTrackingArea?

    override var isFlipped: Bool { true }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let tracking { removeTrackingArea(tracking) }
        let area = NSTrackingArea(rect: .zero, options: [.mouseMoved, .mouseEnteredAndExited, .activeInActiveApp, .inVisibleRect], owner: self, userInfo: nil)
        addTrackingArea(area)
        tracking = area
    }

    private func part(at point: NSPoint, column: Int) -> GridHeaderCell.HoverPart {
        guard column >= 0, let tableView else { return .none }
        let cell = tableView.tableColumns[column].headerCell as? GridHeaderCell
        guard onToggleColumn != nil else { return .sort }
        if cell?.collapsed == true || GridHeaderCell.collapseButtonRect(in: headerRect(ofColumn: column)).contains(point) { return .collapse }
        return .sort
    }

    override func mouseMoved(with event: NSEvent) {
        let point = convert(event.locationInWindow, from: nil)
        let column = self.column(at: point)
        let next = (column: column, part: part(at: point, column: column))
        guard next.column != hovered.column || next.part != hovered.part else { return }
        let previousColumn = hovered.column
        let wasAction: Int? = hovered.part == .collapse ? hovered.column : nil
        hovered = next
        let isAction: Int? = next.part == .collapse ? next.column : nil
        if wasAction != isAction {
            onColumnAction?(isAction)
            needsDisplay = true
        } else {
            if previousColumn >= 0 { setNeedsDisplay(headerRect(ofColumn: previousColumn)) }
            if next.column >= 0 { setNeedsDisplay(headerRect(ofColumn: next.column)) }
        }
    }

    override func mouseExited(with event: NSEvent) {
        if hovered.part == .collapse { onColumnAction?(nil) }
        hovered = (column: -1, part: GridHeaderCell.HoverPart.none)
        needsDisplay = true
    }

    override func mouseDown(with event: NSEvent) {
        let point = convert(event.locationInWindow, from: nil)
        let column = self.column(at: point)
        if let onToggleColumn, column >= 0, part(at: point, column: column) == .collapse {
            onToggleColumn(column)
            return
        }
        super.mouseDown(with: event)
    }

    /// Column geometry the cursor and tooltip rects were built for.
    private var rectSignature = ""

    /// Pointer cursors and tooltips per part: "Sort by X" over the name,
    /// "Collapse X" / "Expand X" over the button. Rects inset 3 pt from the
    /// dividers keep the resize cursor there.
    override func resetCursorRects() {
        super.resetCursorRects()
        removeAllToolTips()
        guard let tableView, onToggleColumn != nil else { return }
        for index in tableView.tableColumns.indices {
            let header = headerRect(ofColumn: index).insetBy(dx: 3, dy: 0)
            guard header.width > 0 else { continue }
            let collapsed = (tableView.tableColumns[index].headerCell as? GridHeaderCell)?.collapsed == true
            let button = collapsed ? header : GridHeaderCell.collapseButtonRect(in: headerRect(ofColumn: index))
            let sort = collapsed ? NSRect.zero : NSRect(x: header.minX, y: header.minY,
                                                        width: max(0, button.minX - 4 - header.minX), height: header.height)
            for rect in [sort, button] where rect.width > 0 {
                addCursorRect(rect, cursor: .pointingHand)
                addToolTip(rect, owner: self, userData: nil)
            }
        }
    }

    /// Text for the tooltip rects above; NSTableHeaderView owns the protocol.
    override func view(_ view: NSView, stringForToolTip tag: NSView.ToolTipTag, point: NSPoint,
                       userData data: UnsafeMutableRawPointer?) -> String {
        let column = self.column(at: point)
        guard column >= 0, let tableColumn = tableView?.tableColumns[column] else { return "" }
        let name = tableColumn.title
        let collapsed = (tableColumn.headerCell as? GridHeaderCell)?.collapsed == true
        if collapsed { return "Expand \(name)" }
        let onButton = GridHeaderCell.collapseButtonRect(in: headerRect(ofColumn: column)).contains(point)
        return onButton ? "Collapse \(name)" : "Sort by \(name)"
    }

    override func layout() {
        super.layout()
        let signature = (tableView?.tableColumns ?? []).map {
            "\($0.width):\(($0.headerCell as? GridHeaderCell)?.collapsed == true)"
        }.joined(separator: ",")
        if signature != rectSignature {
            rectSignature = signature
            window?.invalidateCursorRects(for: self)
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        let action = hovered.part == .collapse ? hovered.column : -1
        for (index, column) in (tableView?.tableColumns ?? []).enumerated() {
            guard let cell = column.headerCell as? GridHeaderCell else { continue }
            cell.interactive = onToggleColumn != nil
            cell.hoverPart = index == hovered.column ? hovered.part : .none
            cell.actionTarget = index == action
            cell.dimmed = action >= 0 && index != action
        }
        Graphite.gridHeader.setFill()
        bounds.fill()
        super.draw(dirtyRect)
        Graphite.border.setFill()
        NSRect(x: 0, y: bounds.height - 1, width: bounds.width, height: 1).fill()
    }
}

enum RowMark { case none, modified, deleted }

final class GridRowView: NSTableRowView {
    static let reuseIdentifier = NSUserInterfaceItemIdentifier("grid-row")

    /// A recycled row view, reset for `row`. NSTableView keeps every row view
    /// its delegate returns until the table goes away, unless the delegate
    /// dequeues them by identifier; each one also holds its layer's backing
    /// store, so a fresh view per row grew without bound while scrolling.
    static func reusable(in tableView: NSTableView, mark: RowMark = .none) -> GridRowView {
        let view = tableView.makeView(withIdentifier: reuseIdentifier, owner: nil) as? GridRowView ?? GridRowView()
        view.identifier = reuseIdentifier
        view.canDrawSubviewsIntoLayer = true
        view.mark = mark
        view.hovered = false
        return view
    }

    private static let deletedHoverFill = NSColor(hex: 0xff6b61, alpha: 0.13)
    private static let rowHoverFill = NSColor(white: 1, alpha: 0.025)
    private static let selectionFill = NSColor(hex: 0x4c9aff, alpha: 0.13)
    private static let selectionHoverFill = NSColor(hex: 0x4c9aff, alpha: 0.16)

    var mark = RowMark.none { didSet { if mark != oldValue { needsDisplay = true } } }
    /// `tbody tr:hover`: a faint wash, stronger on deleted rows.
    var hovered = false { didSet { if hovered != oldValue { needsDisplay = true } } }

    override func drawBackground(in dirtyRect: NSRect) {
        Graphite.bg.setFill()
        bounds.fill()
        if mark == .deleted {
            (hovered ? Self.deletedHoverFill : Graphite.dangerSoft).setFill()
            bounds.fill()
        } else {
            if mark == .modified && !isSelected {
                Graphite.modifiedRowSoft.setFill()
                bounds.fill()
            }
            if hovered {
                Self.rowHoverFill.setFill()
                bounds.fill()
            }
        }
        Graphite.hairline.setFill()
        NSRect(x: 0, y: bounds.height - 1, width: bounds.width, height: 1).fill()
        let edge: NSColor? = mark == .deleted ? Graphite.danger : mark == .modified ? Graphite.modified : nil
        if let edge, !isSelected {
            edge.setFill()
            NSRect(x: 0, y: 0, width: 2, height: bounds.height).fill()
        }
    }

    override func drawSelection(in dirtyRect: NSRect) {
        // A staged delete keeps its red tint when selected, as in the desktop.
        if mark == .deleted {
            (hovered ? Self.deletedHoverFill : Graphite.dangerSoft).setFill()
        } else {
            (hovered ? Self.selectionHoverFill : Self.selectionFill).setFill()
        }
        bounds.fill()
        if mark == .modified {
            Graphite.modifiedRowSoft.setFill()
            bounds.fill()
        }
        let edge = mark == .deleted ? Graphite.danger : mark == .modified ? Graphite.modified : Graphite.accent
        edge.setFill()
        NSRect(x: 0, y: 0, width: 2, height: bounds.height).fill()
    }

    override var isEmphasized: Bool { get { false } set {} }
}

/// One grid cell, drawn directly for speed: value text, NULL styling,
/// numeric alignment, staged-edit fill and dot, staged-delete strikethrough,
/// and a copy button for the full value.
final class GridCellView: NSView {
    private static let actionTargetWash = NSColor(hex: 0x4c9aff, alpha: 0.06)
    private static let cellAttributes: [[NSAttributedString.Key: Any]] = (0..<32).map { bits in
        let deleted = (bits & 16) != 0
        let isNull = (bits & 8) != 0
        let modified = (bits & 4) != 0
        let rightAligned = (bits & 2) != 0
        let dimmed = (bits & 1) != 0
        let baseColor = deleted ? Graphite.danger : isNull ? Graphite.faint : modified ? Graphite.textStrong : Graphite.text
        var attrs: [NSAttributedString.Key: Any] = [
            .font: isNull ? Graphite.italicMono(12) : Graphite.mono(12),
            .foregroundColor: dimmed ? baseColor.withAlphaComponent(0.38) : baseColor,
            .paragraphStyle: rightAligned ? Graphite.truncateRight : Graphite.truncateLeft,
        ]
        if deleted { attrs[.strikethroughStyle] = NSUnderlineStyle.single.rawValue }
        return attrs
    }
    private static let collapsedDots: [(NSAttributedString, NSSize)] = (0..<4).map { bits in
        let deleted = (bits & 2) != 0
        let dimmed = (bits & 1) != 0
        let baseColor = deleted ? Graphite.danger : Graphite.faint
        var attrs: [NSAttributedString.Key: Any] = [
            .font: Graphite.mono(12),
            .foregroundColor: dimmed ? baseColor.withAlphaComponent(0.38) : baseColor,
        ]
        if deleted { attrs[.strikethroughStyle] = NSUnderlineStyle.single.rawValue }
        let str = NSAttributedString(string: "…", attributes: attrs)
        return (str, str.size())
    }

    var value: Any = NSNull() {
        didSet {
            isNullValue = value is NSNull
            previewText = nil
            needsDisplay = true
        }
    }
    var rightAligned = false
    var modified = false
    var deleted = false
    /// A collapsed column shows a faint "…" instead of the value.
    var collapsed = false {
        didSet {
            copyButton?.isHidden = collapsed || (!hovering && copyButton?.isFlashingCopied != true)
            if collapsed != oldValue { needsDisplay = true }
        }
    }
    var onCopy: (() -> Void)?
    private var isNullValue = true
    private var previewText: String?
    private var hovering = false
    /// While a header's collapse/expand control is hovered, other columns
    /// dim and the target column is washed, as `.column-action-*` does.
    var columnAction = ColumnAction.none {
        didSet {
            if columnAction != oldValue {
                copyButton?.alphaValue = columnAction == .dimmed ? 0.38 : 1
                needsDisplay = true
            }
        }
    }

    private var copyButton: GButton?

    private func ensureCopyButton() -> GButton {
        if let copyButton { return copyButton }
        let button = GButton(icon: .copy, style: .icon, tooltip: "Copy value") { [weak self] in
            guard let self else { return }
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(displayValue(self.value), forType: .string)
            self.copyButton?.flashCopied { [weak self] in
                guard let self else { return }
                self.copyButton?.isHidden = self.collapsed || !self.hovering
            }
            self.onCopy?()
        }
        button.alphaValue = columnAction == .dimmed ? 0.38 : 1
        addSubview(button)
        NSLayoutConstraint.activate([
            button.widthAnchor.constraint(equalToConstant: 28),
            button.heightAnchor.constraint(equalToConstant: 28),
            button.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -4),
            button.centerYAnchor.constraint(equalTo: centerYAnchor),
        ])
        copyButton = button
        return button
    }

    private static func makePreview(_ value: Any) -> String {
        if value is NSNull { return "NULL" }
        let raw: String
        if let text = value as? String {
            raw = String(text.prefix(200))
        } else if value is NSNumber {
            raw = String(displayValue(value).prefix(200))
        } else if value is [Any] || value is [String: Any] {
            var out = ""
            out.reserveCapacity(204)
            var remaining = 200
            appendJSONPreview(value, into: &out, remaining: &remaining)
            raw = out
        } else {
            raw = String(displayValue(value).prefix(200))
        }
        return raw.contains("\n") ? raw.replacingOccurrences(of: "\n", with: " ") : raw
    }

    private static func append(_ chunk: String, into out: inout String, remaining: inout Int) {
        guard remaining > 0 else { return }
        if chunk.count <= remaining {
            out.append(chunk)
            remaining -= chunk.count
        } else {
            out.append(contentsOf: chunk.prefix(remaining))
            remaining = 0
        }
    }

    private static func appendJSONString(_ text: String, into out: inout String, remaining: inout Int) {
        append("\"", into: &out, remaining: &remaining)
        for scalar in text.unicodeScalars {
            guard remaining > 0 else { return }
            switch scalar {
            case "\"": append("\\\"", into: &out, remaining: &remaining)
            case "\\": append("\\\\", into: &out, remaining: &remaining)
            case "\n": append("\\n", into: &out, remaining: &remaining)
            case "\r": append("\\r", into: &out, remaining: &remaining)
            case "\t": append("\\t", into: &out, remaining: &remaining)
            default:
                if scalar.value < 0x20 {
                    append(String(format: "\\u%04x", scalar.value), into: &out, remaining: &remaining)
                } else {
                    out.unicodeScalars.append(scalar)
                    remaining -= 1
                }
            }
        }
        append("\"", into: &out, remaining: &remaining)
    }

    private static func appendJSONPreview(_ value: Any, into out: inout String, remaining: inout Int) {
        guard remaining > 0 else { return }
        if value is NSNull {
            append("null", into: &out, remaining: &remaining)
        } else if let text = value as? String {
            appendJSONString(text, into: &out, remaining: &remaining)
        } else if let number = value as? NSNumber {
            append(displayValue(number), into: &out, remaining: &remaining)
        } else if let array = value as? [Any] {
            append("[", into: &out, remaining: &remaining)
            for (index, item) in array.enumerated() {
                guard remaining > 0 else { return }
                if index > 0 { append(",", into: &out, remaining: &remaining) }
                appendJSONPreview(item, into: &out, remaining: &remaining)
            }
            append("]", into: &out, remaining: &remaining)
        } else if let dict = value as? [String: Any] {
            append("{", into: &out, remaining: &remaining)
            if dict.count <= 128 {
                for (index, key) in dict.keys.sorted().enumerated() {
                    guard remaining > 0 else { return }
                    if index > 0 { append(",", into: &out, remaining: &remaining) }
                    appendJSONString(key, into: &out, remaining: &remaining)
                    append(":", into: &out, remaining: &remaining)
                    appendJSONPreview(dict[key] ?? NSNull(), into: &out, remaining: &remaining)
                }
            } else {
                var first = true
                for (key, item) in dict {
                    guard remaining > 0 else { return }
                    if !first { append(",", into: &out, remaining: &remaining) }
                    first = false
                    appendJSONString(key, into: &out, remaining: &remaining)
                    append(":", into: &out, remaining: &remaining)
                    appendJSONPreview(item, into: &out, remaining: &remaining)
                }
            }
            append("}", into: &out, remaining: &remaining)
        } else {
            append(String(describing: value), into: &out, remaining: &remaining)
        }
    }

    enum ColumnAction { case none, target, dimmed }

    override init(frame: NSRect) {
        super.init(frame: frame)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    override var isFlipped: Bool { true }

    override func prepareForReuse() {
        super.prepareForReuse()
        hovering = false
        previewText = nil
        copyButton?.cancelCopyFlash()
        copyButton?.isHidden = true
        columnAction = .none
    }

    func setHovered(_ next: Bool) {
        guard hovering != next else { return }
        hovering = next
        if hovering && !collapsed {
            ensureCopyButton().isHidden = false
        } else {
            copyButton?.isHidden = collapsed || copyButton?.isFlashingCopied != true
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        if columnAction == .target {
            Self.actionTargetWash.setFill()
            bounds.fill()
        }
        if modified && !deleted {
            Graphite.modifiedSoft.setFill()
            bounds.fill()
            Graphite.modified.setFill()
            NSBezierPath(ovalIn: NSRect(x: bounds.maxX - 8.5, y: 3.5, width: 5, height: 5)).fill()
        }
        let dimmed = columnAction == .dimmed
        if collapsed {
            let (dots, size) = Self.collapsedDots[(deleted ? 2 : 0) | (dimmed ? 1 : 0)]
            dots.draw(at: NSPoint(x: (bounds.width - size.width) / 2, y: (bounds.height - size.height) / 2))
            return
        }
        let preview: String
        if let cached = previewText {
            preview = cached
        } else {
            let computed = Self.makePreview(value)
            previewText = computed
            preview = computed
        }
        let bits = (deleted ? 16 : 0) | (isNullValue ? 8 : 0) | (modified ? 4 : 0) | (rightAligned ? 2 : 0) | (dimmed ? 1 : 0)
        let height = Graphite.mono12LineHeight
        (preview as NSString).draw(with: NSRect(x: 10, y: (bounds.height - height) / 2, width: bounds.width - 46, height: height),
                                   options: [.usesLineFragmentOrigin, .truncatesLastVisibleLine],
                                   attributes: Self.cellAttributes[bits])
    }

    override func accessibilityRole() -> NSAccessibility.Role? { .cell }
    override func accessibilityValue() -> Any? { displayValue(value) }
    override func accessibilityChildren() -> [Any]? {
        guard let copyButton, !copyButton.isHidden else { return [] }
        return [copyButton]
    }
    override func isAccessibilityElement() -> Bool { true }
}

/// NSTableView with Graphite chrome and grid keyboard handling.
final class GridTableView: NSTableView {
    var onDelete: (() -> Void)?
    var onEscape: (() -> Void)?
    var onCopy: (() -> Void)?
    /// The row under the pointer, or nil when it leaves the grid.
    var onHoverRow: ((Int?) -> Void)?
    private var hoveredRow: Int?
    private var hoveredCell: (row: Int, col: Int)?

    override init(frame: NSRect) {
        super.init(frame: frame)
        backgroundColor = Graphite.bg
        rowHeight = Graphite.rowHeight
        intercellSpacing = .zero
        gridStyleMask = []
        usesAlternatingRowBackgroundColors = false
        allowsColumnReordering = false
        allowsColumnResizing = true
        allowsMultipleSelection = true
        allowsEmptySelection = true
        columnAutoresizingStyle = .noColumnAutoresizing
        selectionHighlightStyle = .regular
        focusRingType = .none
        style = .plain
        let header = GridHeaderView(frame: NSRect(x: 0, y: 0, width: 100, height: Graphite.headerHeight))
        headerView = header
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    override func keyDown(with event: NSEvent) {
        if (event.keyCode == 51 || event.keyCode == 117), let onDelete {
            onDelete()
        } else if event.keyCode == 53, let onEscape {
            onEscape()
        } else {
            super.keyDown(with: event)
        }
    }

    @objc func copy(_ sender: Any?) { onCopy?() }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        trackingAreas.filter { $0.owner === self }.forEach(removeTrackingArea)
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseMoved, .mouseEnteredAndExited, .activeInActiveApp, .inVisibleRect],
                                       owner: self, userInfo: nil))
    }

    override func mouseMoved(with event: NSEvent) {
        super.mouseMoved(with: event)
        let point = convert(event.locationInWindow, from: nil)
        let row = self.row(at: point)
        let col = self.column(at: point)
        let nextCell: (row: Int, col: Int)? = (row >= 0 && col >= 0) ? (row, col) : nil
        if hoveredCell?.row != nextCell?.row || hoveredCell?.col != nextCell?.col {
            setHoveredCell(hoveredCell, false)
            hoveredCell = nextCell
            setHoveredCell(nextCell, true)
        }
        let hovered = row >= 0 ? row : nil
        guard hovered != hoveredRow else { return }
        setHovered(hoveredRow, false)
        hoveredRow = hovered
        setHovered(hovered, true)
        onHoverRow?(hovered)
    }

    override func mouseExited(with event: NSEvent) {
        super.mouseExited(with: event)
        setHoveredCell(hoveredCell, false)
        hoveredCell = nil
        setHovered(hoveredRow, false)
        hoveredRow = nil
        onHoverRow?(nil)
    }

    private func setHoveredCell(_ cell: (row: Int, col: Int)?, _ hovered: Bool) {
        guard let cell, cell.row >= 0, cell.row < numberOfRows, cell.col >= 0, cell.col < numberOfColumns else { return }
        (view(atColumn: cell.col, row: cell.row, makeIfNecessary: false) as? GridCellView)?.setHovered(hovered)
    }

    private func setHovered(_ row: Int?, _ hovered: Bool) {
        guard let row, row < numberOfRows else { return }
        (rowView(atRow: row, makeIfNecessary: false) as? GridRowView)?.hovered = hovered
    }

    /// Clicking below the last row keeps the selection, as in the desktop.
    override func mouseDown(with event: NSEvent) {
        guard row(at: convert(event.locationInWindow, from: nil)) >= 0 else { return }
        super.mouseDown(with: event)
    }

    override func drawBackground(inClipRect clipRect: NSRect) {
        Graphite.bg.setFill()
        clipRect.fill()
    }

    func addGridColumn(id: String, title: String, dataType: String, primaryKey: Bool, width: CGFloat, rightAligned: Bool) {
        let column = NSTableColumn(identifier: .init(id))
        let cell = GridHeaderCell(textCell: title)
        cell.dataType = dataType
        cell.primaryKey = primaryKey
        cell.rightAligned = rightAligned
        column.headerCell = cell
        column.title = title
        column.width = width
        column.minWidth = 70
        column.maxWidth = 800
        column.resizingMask = .userResizingMask
        addTableColumn(column)
    }
}

func gridScroll(_ table: NSTableView) -> NSScrollView {
    let scroll = NSScrollView()
    scroll.translatesAutoresizingMaskIntoConstraints = false
    scroll.documentView = table
    scroll.hasVerticalScroller = true
    scroll.hasHorizontalScroller = true
    scroll.autohidesScrollers = true
    scroll.scrollerStyle = .overlay
    scroll.drawsBackground = true
    scroll.backgroundColor = Graphite.bg
    scroll.borderType = .noBorder
    return scroll
}

/// The desktop's `defaultColumnWidth`, rule for rule.
func defaultColumnWidth(_ column: Column) -> CGFloat {
    let type = column.dataType.lowercased()
    if type.contains("json") || type.contains("array") { return 320 }
    if type.contains("timestamp") { return 230 }
    if type.contains("text") || type.contains("character") || type.contains("uuid") { return 220 }
    if type.hasPrefix("bool") { return 110 }
    if column.numeric { return 130 }
    return 160
}

/// Read-only query results.
final class ResultGrid: NSObject, NSTableViewDataSource, NSTableViewDelegate {
    let table = GridTableView()
    lazy var scroll = gridScroll(table)
    var onCopyValue: (() -> Void)?
    var onCopyRows: ((Int) -> Void)?
    private var rows: [[Any]] = []
    private var numeric: [Bool] = []

    override init() {
        super.init()
        table.dataSource = self
        table.delegate = self
        table.allowsMultipleSelection = true
        // Like the desktop's auto-width result table, columns share the width.
        table.columnAutoresizingStyle = .uniformColumnAutoresizingStyle
        table.onCopy = { [weak self] in self?.copySelection() }
    }

    private var columnNames: [String] = []

    /// ⌘C copies the selected result rows, or all of them, as CSV.
    private func copySelection() {
        let selected = table.selectedRowIndexes
        let picked = selected.isEmpty ? rows : selected.compactMap { rows.indices.contains($0) ? rows[$0] : nil }
        let columns = columnNames
        let count = picked.count
        if count > 200 {
            DispatchQueue.global(qos: .userInitiated).async { [weak self] in
                let text = Helpers.csv(columns: columns, rows: picked)
                DispatchQueue.main.async {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(text, forType: .string)
                    self?.onCopyRows?(count)
                }
            }
        } else {
            let text = Helpers.csv(columns: columns, rows: picked)
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text, forType: .string)
            onCopyRows?(count)
        }
    }

    func show(columns: [[String: Any]], rows: [[Any]]) {
        // AppKit can request cells for cached rows while columns change.
        // Retire the previous row views before rebuilding the result schema.
        self.rows = []
        table.reloadData()
        table.tableColumns.forEach(table.removeTableColumn)
        let models = columns.map(Column.init(raw:))
        numeric = models.map(\.numeric)
        columnNames = models.map(\.name)
        for (index, model) in models.enumerated() {
            table.addGridColumn(id: String(index), title: model.name, dataType: "", primaryKey: false,
                                width: defaultColumnWidth(model), rightAligned: model.numeric)
        }
        self.rows = rows
        table.reloadData()
        // After layout, spread spare width across the columns, like the
        // desktop's auto-width result table.
        DispatchQueue.main.async { [weak self] in self?.fillWidth() }
    }

    private func fillWidth() {
        guard let available = table.enclosingScrollView?.contentView.bounds.width, !table.tableColumns.isEmpty else { return }
        let total = table.tableColumns.reduce(0) { $0 + $1.width + table.intercellSpacing.width }
        guard total < available - 1 else { return }
        let extra = (available - total) / CGFloat(table.tableColumns.count)
        for column in table.tableColumns { column.width += extra }
    }

    func numberOfRows(in tableView: NSTableView) -> Int { rows.count }

    func tableView(_ tableView: NSTableView, rowViewForRow row: Int) -> NSTableRowView? { GridRowView.reusable(in: tableView) }

    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        guard rows.indices.contains(row), let tableColumn,
              let index = Int(tableColumn.identifier.rawValue) else { return nil }
        let cell = (tableView.makeView(withIdentifier: .init("result-cell"), owner: nil) as? GridCellView) ?? {
            let view = GridCellView()
            view.identifier = .init("result-cell")
            return view
        }()
        cell.rightAligned = numeric.indices.contains(index) && numeric[index]
        cell.modified = false
        cell.deleted = false
        cell.value = rows[row].indices.contains(index) ? rows[row][index] : NSNull()
        cell.onCopy = { [weak self] in self?.onCopyValue?() }
        return cell
    }
}
