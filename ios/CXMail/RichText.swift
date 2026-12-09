import UIKit

/// Converts a draft's simple prose markup (paragraphs, bold, italic, underline,
/// links, bulleted and numbered lists, headings) to editable attributed text and
/// back. The mini sanitizes the markup on both ends; this only has to be faithful.
///
/// In the editor a list item is a paragraph that starts with "• " or "1. ", so the
/// list survives typing, pasting and the plain-text alternative without any
/// hidden structure. Each line is one paragraph; an empty line is a blank one.
enum RichText {
    /// Paragraph-level block tag (h1–h3) carried on a heading's characters.
    static let blockKey = NSAttributedString.Key("cxBlock")
    static let bullet = "• "

    static var baseFont: UIFont { .preferredFont(forTextStyle: .body) }
    static var headingFont: UIFont {
        UIFont.preferredFont(forTextStyle: .title3).withTraits(.traitBold)
    }

    // MARK: - Markup → attributed text

    static func attributed(from html: String) -> NSAttributedString {
        let out = NSMutableAttributedString()
        var bold = 0, italic = 0, underline = 0
        var links: [URL?] = []
        var lists: [(ordered: Bool, next: Int)] = []
        var heading: String?
        var lineStart = true

        func endLine() {
            if out.length > 0, !out.string.hasSuffix("\n") { out.append(NSAttributedString(string: "\n")) }
            lineStart = true
        }
        func appendText(_ raw: String) {
            var text = raw.replacingOccurrences(of: #"\s+"#, with: " ", options: .regularExpression)
            if lineStart { text = String(text.drop(while: { $0 == " " })) }
            guard !text.isEmpty else { return }
            text = decodeEntities(text).replacingOccurrences(of: "\u{00A0}", with: " ")
            var traits: UIFontDescriptor.SymbolicTraits = []
            if bold > 0 || heading != nil { traits.insert(.traitBold) }
            if italic > 0 { traits.insert(.traitItalic) }
            var attributes: [NSAttributedString.Key: Any] = [
                .font: (heading != nil ? headingFont : baseFont).withTraits(traits),
            ]
            if underline > 0 { attributes[.underlineStyle] = NSUnderlineStyle.single.rawValue }
            if let link = links.last(where: { $0 != nil }) ?? nil { attributes[.link] = link }
            if let heading { attributes[blockKey] = heading }
            out.append(NSAttributedString(string: text, attributes: attributes))
            lineStart = false
        }

        let tag = try! NSRegularExpression(pattern: #"<(/?)([a-zA-Z][a-zA-Z0-9]*)([^>]*)>"#)
        let href = try! NSRegularExpression(pattern: #"href\s*=\s*("([^"]*)"|'([^']*)'|([^\s>]+))"#, options: .caseInsensitive)
        let source = html as NSString
        var cursor = 0
        for match in tag.matches(in: html, range: NSRange(location: 0, length: source.length)) {
            if match.range.location > cursor {
                appendText(source.substring(with: NSRange(location: cursor, length: match.range.location - cursor)))
            }
            cursor = match.range.location + match.range.length
            let closing = match.range(at: 1).length > 0
            let name = source.substring(with: match.range(at: 2)).lowercased()
            let attrs = source.substring(with: match.range(at: 3))
            switch (name, closing) {
            case ("br", _):
                out.append(NSAttributedString(string: "\n")); lineStart = true
            case ("p", _), ("div", _):
                endLine()
            case ("h1", false), ("h2", false), ("h3", false):
                endLine(); heading = name
            case ("h1", true), ("h2", true), ("h3", true):
                heading = nil; endLine()
            case ("ul", false), ("ol", false):
                endLine(); lists.append((name == "ol", 1))
            case ("ul", true), ("ol", true):
                if !lists.isEmpty { lists.removeLast() }
                endLine()
            case ("li", false):
                endLine()
                var marker = bullet
                if let last = lists.last, last.ordered {
                    marker = "\(last.next). "
                    lists[lists.count - 1].next += 1
                }
                out.append(NSAttributedString(string: marker, attributes: [.font: baseFont]))
                lineStart = true
            case ("li", true):
                endLine()
            case ("strong", false), ("b", false): bold += 1
            case ("strong", true), ("b", true): bold = max(0, bold - 1)
            case ("em", false), ("i", false): italic += 1
            case ("em", true), ("i", true): italic = max(0, italic - 1)
            case ("u", false): underline += 1
            case ("u", true): underline = max(0, underline - 1)
            case ("a", false):
                let found = href.firstMatch(in: attrs, range: NSRange(location: 0, length: (attrs as NSString).length))
                let value = found.flatMap { m in
                    (2...4).lazy.map { m.range(at: $0) }.first { $0.location != NSNotFound }
                        .map { decodeEntities((attrs as NSString).substring(with: $0)) }
                }
                links.append(value.flatMap(URL.init(string:)))
            case ("a", true):
                if !links.isEmpty { links.removeLast() }
            default: break
            }
        }
        if cursor < source.length { appendText(source.substring(from: cursor)) }
        // Trim blank lines at either end.
        while out.string.hasSuffix("\n") || out.string.hasSuffix(" ") {
            out.deleteCharacters(in: NSRange(location: out.length - 1, length: 1))
        }
        while out.string.hasPrefix("\n") { out.deleteCharacters(in: NSRange(location: 0, length: 1)) }
        restyle(out)
        return out
    }

    // MARK: - Attributed text → markup

    static func html(from text: NSAttributedString) -> String {
        let string = text.string as NSString
        var blocks: [String] = []
        var openList: String?
        func closeList() {
            if let list = openList { blocks.append("</\(list)>"); openList = nil }
        }
        var lines: [NSRange] = []
        string.enumerateSubstrings(in: NSRange(location: 0, length: string.length),
                                   options: [.byParagraphs, .substringNotRequired]) { _, range, _, _ in
            lines.append(range)
        }
        // A trailing newline starts one more, empty, paragraph.
        if string.hasSuffix("\n") { lines.append(NSRange(location: string.length, length: 0)) }
        // Leading and trailing blank lines carry nothing.
        while let first = lines.first, isBlank(string.substring(with: first)) { lines.removeFirst() }
        while let last = lines.last, isBlank(string.substring(with: last)) { lines.removeLast() }

        for line in lines {
            let content = string.substring(with: line)
            if let marker = listMarker(content) {
                let kind = marker.ordered ? "ol" : "ul"
                if openList != kind { closeList(); blocks.append("<\(kind)>"); openList = kind }
                let inner = NSRange(location: line.location + marker.length, length: line.length - marker.length)
                blocks.append("<li>\(inline(text, inner, heading: false))</li>")
                continue
            }
            closeList()
            if isBlank(content) { blocks.append("<p><br></p>"); continue }
            let block = line.length > 0 ? text.attribute(blockKey, at: line.location, effectiveRange: nil) as? String : nil
            if let block, ["h1", "h2", "h3"].contains(block) {
                blocks.append("<\(block)>\(inline(text, line, heading: true))</\(block)>")
            } else {
                blocks.append("<p>\(inline(text, line, heading: false))</p>")
            }
        }
        closeList()
        return blocks.joined()
    }

    private struct RunStyle: Equatable { var bold = false, italic = false, underline = false, link: String? }

    private static func inline(_ text: NSAttributedString, _ range: NSRange, heading: Bool) -> String {
        var runs: [(RunStyle, String)] = []
        text.enumerateAttributes(in: range) { attributes, run, _ in
            var style = RunStyle()
            if let font = attributes[.font] as? UIFont {
                style.bold = !heading && font.fontDescriptor.symbolicTraits.contains(.traitBold)
                style.italic = font.fontDescriptor.symbolicTraits.contains(.traitItalic)
            }
            if let value = attributes[.underlineStyle] as? Int, value != 0 { style.underline = true }
            if let url = attributes[.link] as? URL { style.link = url.absoluteString }
            else if let url = attributes[.link] as? String { style.link = url }
            let piece = (text.string as NSString).substring(with: run)
            if let last = runs.last, last.0 == style { runs[runs.count - 1].1 += piece }
            else { runs.append((style, piece)) }
        }
        return runs.map { style, piece in
            var html = escape(piece)
            if style.underline { html = "<u>\(html)</u>" }
            if style.italic { html = "<em>\(html)</em>" }
            if style.bold { html = "<strong>\(html)</strong>" }
            if let link = style.link { html = "<a href=\"\(escape(link))\">\(html)</a>" }
            return html
        }.joined()
    }

    // MARK: - Shared presentation

    /// Normalizes fonts, color and paragraph layout. Keeps only what the markup
    /// carries (bold, italic, underline, links, heading), so pasted text from
    /// another app can't bring sizes or colors the saved email won't have.
    static func restyle(_ text: NSMutableAttributedString) {
        let string = text.string as NSString
        let full = NSRange(location: 0, length: string.length)
        guard full.length > 0 else { return }
        text.beginEditing()
        text.enumerateAttributes(in: full) { attributes, run, _ in
            let traits = (attributes[.font] as? UIFont)?.fontDescriptor.symbolicTraits ?? []
            let heading = attributes[blockKey] != nil
            let kept = traits.intersection([.traitBold, .traitItalic])
            text.addAttribute(.font, value: (heading ? headingFont : baseFont).withTraits(kept), range: run)
        }
        text.removeAttribute(.backgroundColor, range: full)
        text.removeAttribute(.strikethroughStyle, range: full)
        text.removeAttribute(.shadow, range: full)
        text.removeAttribute(.kern, range: full)
        text.removeAttribute(.baselineOffset, range: full)
        text.addAttribute(.foregroundColor, value: UIColor.label, range: full)
        string.enumerateSubstrings(in: full, options: [.byParagraphs, .substringNotRequired]) { _, line, enclosing, _ in
            let style = NSMutableParagraphStyle()
            style.paragraphSpacing = 6
            if let marker = listMarker(string.substring(with: line)) {
                let prefix = string.substring(with: NSRange(location: line.location, length: marker.length))
                style.headIndent = ceil((prefix as NSString).size(withAttributes: [.font: baseFont]).width)
                style.paragraphSpacing = 3
                // Markers never carry inline formatting.
                text.addAttribute(.font, value: baseFont, range: NSRange(location: line.location, length: marker.length))
                text.removeAttribute(.underlineStyle, range: NSRange(location: line.location, length: marker.length))
                text.removeAttribute(.link, range: NSRange(location: line.location, length: marker.length))
            }
            text.addAttribute(.paragraphStyle, value: style, range: enclosing)
        }
        text.endEditing()
    }

    /// The list marker at the start of a line, if any.
    static func listMarker(_ line: String) -> (ordered: Bool, length: Int)? {
        if line.hasPrefix(bullet) { return (false, (bullet as NSString).length) }
        let digits = line.prefix(while: \.isNumber)
        guard !digits.isEmpty, digits.count <= 3, line.dropFirst(digits.count).hasPrefix(". ") else { return nil }
        return (true, digits.count + 2)
    }

    private static func isBlank(_ line: String) -> Bool {
        line.trimmingCharacters(in: .whitespaces).isEmpty
    }

    private static func escape(_ text: String) -> String {
        text.replacingOccurrences(of: "&", with: "&amp;").replacingOccurrences(of: "<", with: "&lt;")
            .replacingOccurrences(of: ">", with: "&gt;").replacingOccurrences(of: "\"", with: "&quot;")
    }

    static func decodeEntities(_ text: String) -> String {
        guard text.contains("&") else { return text }
        let named = ["amp": "&", "lt": "<", "gt": ">", "quot": "\"", "apos": "'", "nbsp": "\u{00A0}",
                     "mdash": "—", "ndash": "–", "hellip": "…", "rsquo": "’", "lsquo": "‘",
                     "rdquo": "”", "ldquo": "“", "bull": "•", "copy": "©", "reg": "®", "trade": "™"]
        let entity = try! NSRegularExpression(pattern: #"&(#x[0-9a-fA-F]+|#[0-9]+|[a-zA-Z]+);"#)
        let source = text as NSString
        var out = ""
        var cursor = 0
        for match in entity.matches(in: text, range: NSRange(location: 0, length: source.length)) {
            out += source.substring(with: NSRange(location: cursor, length: match.range.location - cursor))
            let body = source.substring(with: match.range(at: 1))
            var decoded: String?
            if body.hasPrefix("#x") || body.hasPrefix("#X") {
                decoded = UInt32(body.dropFirst(2), radix: 16).flatMap(Unicode.Scalar.init).map { String($0) }
            } else if body.hasPrefix("#") {
                decoded = UInt32(body.dropFirst()).flatMap(Unicode.Scalar.init).map { String($0) }
            } else {
                decoded = named[body]
            }
            out += decoded ?? source.substring(with: match.range)
            cursor = match.range.location + match.range.length
        }
        return out + source.substring(from: cursor)
    }
}

extension UIFont {
    func withTraits(_ traits: UIFontDescriptor.SymbolicTraits) -> UIFont {
        guard let descriptor = fontDescriptor.withSymbolicTraits(traits) else { return self }
        return UIFont(descriptor: descriptor, size: 0)
    }
}
