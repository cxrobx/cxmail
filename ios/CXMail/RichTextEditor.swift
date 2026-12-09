import SwiftUI
import UIKit

/// Lets SwiftUI formatting buttons act on the editor's selection.
@MainActor final class RichTextController {
    fileprivate weak var view: ImagePastingTextView?
    fileprivate var changed: () -> Void = {}

    func toggleBold() { toggle(.traitBold) }
    func toggleItalic() { toggle(.traitItalic) }

    private func toggle(_ trait: UIFontDescriptor.SymbolicTraits) {
        guard let view else { return }
        let range = view.selectedRange
        if range.length == 0 {
            let font = view.typingAttributes[.font] as? UIFont ?? RichText.baseFont
            var traits = font.fontDescriptor.symbolicTraits
            if traits.contains(trait) { traits.remove(trait) } else { traits.insert(trait) }
            view.typingAttributes[.font] = font.withTraits(traits.intersection([.traitBold, .traitItalic]))
            return
        }
        let storage = view.textStorage
        var all = true
        storage.enumerateAttribute(.font, in: range) { value, _, stop in
            if !((value as? UIFont)?.fontDescriptor.symbolicTraits.contains(trait) ?? false) { all = false; stop.pointee = true }
        }
        storage.beginEditing()
        storage.enumerateAttribute(.font, in: range) { value, run, _ in
            let font = value as? UIFont ?? RichText.baseFont
            var traits = font.fontDescriptor.symbolicTraits.intersection([.traitBold, .traitItalic])
            if all { traits.remove(trait) } else { traits.insert(trait) }
            storage.addAttribute(.font, value: font.withTraits(traits), range: run)
        }
        storage.endEditing()
        view.selectedRange = range
        changed()
    }

    /// Bullets every line in the selection, or removes the bullets when all have one.
    func toggleList() {
        guard let view else { return }
        let storage = view.textStorage
        let string = storage.string as NSString
        let lines = string.paragraphRange(for: view.selectedRange)
        var starts: [NSRange] = []
        string.enumerateSubstrings(in: lines, options: [.byParagraphs, .substringNotRequired]) { _, line, _, _ in
            starts.append(line)
        }
        if starts.isEmpty { starts = [NSRange(location: lines.location, length: 0)] }
        let bulleted = starts.allSatisfy { RichText.listMarker(string.substring(with: $0))?.ordered == false }
        var selection = view.selectedRange
        storage.beginEditing()
        for line in starts.reversed() {
            let marker = RichText.listMarker(string.substring(with: line))
            let removeLength = marker?.length ?? 0
            let insert = bulleted ? "" : RichText.bullet
            storage.replaceCharacters(in: NSRange(location: line.location, length: removeLength),
                                      with: NSAttributedString(string: insert, attributes: [.font: RichText.baseFont]))
            let delta = (insert as NSString).length - removeLength
            if line.location < selection.location { selection.location = max(line.location, selection.location + delta) }
            else if line.location < NSMaxRange(selection) { selection.length = max(0, selection.length + delta) }
        }
        storage.endEditing()
        view.selectedRange = NSRange(location: min(selection.location, storage.length),
                                     length: min(selection.length, storage.length - min(selection.location, storage.length)))
        changed()
    }
}

/// The draft body with its formatting: bullets, numbered lists, bold, italic,
/// underline and links. Writes the edited markup and its plain-text alternative.
struct RichTextEditor: UIViewRepresentable {
    @Binding var html: String
    @Binding var text: String
    @Binding var isFocused: Bool
    var controller: RichTextController
    var placeholder: String
    var identifier: String
    var onPasteImages: ([Data]) -> Void

    func makeUIView(context: Context) -> ImagePastingTextView {
        let view = ImagePastingTextView()
        view.delegate = context.coordinator
        view.font = RichText.baseFont
        view.backgroundColor = .clear
        view.textContainerInset = .zero
        view.textContainer.lineFragmentPadding = 0
        view.isScrollEnabled = false
        view.allowsEditingTextAttributes = true
        view.linkTextAttributes = [.foregroundColor: UIColor.tintColor, .underlineStyle: NSUnderlineStyle.single.rawValue]
        view.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        view.accessibilityIdentifier = identifier
        view.placeholder = placeholder
        view.onPasteImages = { onPasteImages($0) }
        load(html, into: view, context.coordinator)
        bind(view, context.coordinator)
        return view
    }

    func updateUIView(_ view: ImagePastingTextView, context: Context) {
        context.coordinator.parent = self
        view.onPasteImages = { onPasteImages($0) }
        bind(view, context.coordinator)
        // Another revision replaced the text (not this editor's own change).
        if html != context.coordinator.lastHTML { load(html, into: view, context.coordinator) }
        if isFocused && !view.isFirstResponder && view.window != nil {
            DispatchQueue.main.async { view.becomeFirstResponder() }
        } else if !isFocused && view.isFirstResponder {
            DispatchQueue.main.async { view.resignFirstResponder() }
        }
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView view: ImagePastingTextView, context: Context) -> CGSize? {
        let width = proposal.width ?? 320
        let fitted = view.sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude)).height
        return CGSize(width: width, height: ceil(max(fitted, RichText.baseFont.lineHeight * 3)))
    }

    private func bind(_ view: ImagePastingTextView, _ coordinator: Coordinator) {
        controller.view = view
        controller.changed = { [weak view] in
            guard let view else { return }
            coordinator.textViewDidChange(view)
        }
    }

    private func load(_ markup: String, into view: ImagePastingTextView, _ coordinator: Coordinator) {
        view.attributedText = RichText.attributed(from: markup)
        view.typingAttributes = [.font: RichText.baseFont, .foregroundColor: UIColor.label]
        view.refreshPlaceholder()
        view.invalidateIntrinsicContentSize()
        // Untouched text hands back the markup it was given, byte for byte, so the
        // mini keeps the stored draft exactly.
        coordinator.lastHTML = markup
    }

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    final class Coordinator: NSObject, UITextViewDelegate {
        var parent: RichTextEditor
        var lastHTML = ""
        init(_ parent: RichTextEditor) { self.parent = parent }

        func textViewDidChange(_ view: UITextView) {
            if view.markedTextRange == nil {
                let selection = view.selectedRange
                let typing = view.typingAttributes
                RichText.restyle(view.textStorage)
                view.selectedRange = selection
                view.typingAttributes = typing
            }
            let markup = RichText.html(from: view.attributedText)
            lastHTML = markup
            parent.html = markup
            parent.text = view.text
            (view as? ImagePastingTextView)?.refreshPlaceholder()
            view.invalidateIntrinsicContentSize()
        }

        /// Return inside a list item continues the list; on an empty item it ends it.
        func textView(_ view: UITextView, shouldChangeTextIn range: NSRange, replacementText text: String) -> Bool {
            guard text == "\n", range.length == 0 else { return true }
            let string = view.textStorage.string as NSString
            let line = string.paragraphRange(for: NSRange(location: range.location, length: 0))
            var content = string.substring(with: line)
            if content.hasSuffix("\n") { content.removeLast() }
            guard let marker = RichText.listMarker(content) else { return true }
            if (content as NSString).length == marker.length {
                view.textStorage.replaceCharacters(in: NSRange(location: line.location, length: marker.length), with: "")
                view.selectedRange = NSRange(location: line.location, length: 0)
                textViewDidChange(view)
                return false
            }
            var next = RichText.bullet
            if marker.ordered, let number = Int(content.prefix(while: \.isNumber)) { next = "\(number + 1). " }
            let inserted = NSAttributedString(string: "\n" + next, attributes: [.font: RichText.baseFont])
            view.textStorage.replaceCharacters(in: range, with: inserted)
            view.selectedRange = NSRange(location: range.location + inserted.length, length: 0)
            view.typingAttributes = [.font: RichText.baseFont, .foregroundColor: UIColor.label]
            textViewDidChange(view)
            return false
        }

        func textViewDidBeginEditing(_ view: UITextView) { if !parent.isFocused { parent.isFocused = true } }
        func textViewDidEndEditing(_ view: UITextView) { if parent.isFocused { parent.isFocused = false } }
    }
}

/// Bold, italic and bulleted-list controls for the formatted draft body.
struct RichTextControls: View {
    let controller: RichTextController

    var body: some View {
        HStack(spacing: 4) {
            control("bold", label: "Bold", id: "formatBold") { controller.toggleBold() }
            control("italic", label: "Italic", id: "formatItalic") { controller.toggleItalic() }
            control("list.bullet", label: "Bulleted list", id: "formatList") { controller.toggleList() }
        }
    }

    private func control(_ symbol: String, label: String, id: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol).font(.body.weight(.medium))
                .frame(width: 44, height: 44).contentShape(Rectangle())
        }
        .accessibilityLabel(label)
        .accessibilityIdentifier(id)
    }
}
