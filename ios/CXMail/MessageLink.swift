import Foundation

/// A link to one received email, or to its conversation:
///
///   cxmail://message/<Message-ID>?account=<address>&folder=<name>&uid=<n>
///   cxmail://thread/<Message-ID>?…
///
/// CXMail's MCP adds these to every message it shows an agent. The Message-ID is
/// the key; the query values only pick the copy. Same rules as the Mac's
/// `parseMessageLink` (src/lib/messageLink.ts). Navigation only: the phone looks
/// the email up on its own configured mini, and a link can't change that server.
struct MessageLink: Hashable {
    enum Kind: String { case message, thread }
    var kind: Kind
    var messageID: String
    var account: String?
    var folder: String?
    var uid: Int?

    static func parse(_ url: URL) -> MessageLink? {
        guard let c = URLComponents(url: url, resolvingAgainstBaseURL: false),
              c.scheme?.lowercased() == "cxmail", let kind = Kind(rawValue: c.host?.lowercased() ?? ""),
              c.user == nil, c.password == nil, c.port == nil else { return nil }
        var path = c.percentEncodedPath.dropFirst()
        if path.hasSuffix("/") { path = path.dropLast() }
        // One segment with an "@". The Mac's own Needs You links have two and none.
        guard !path.contains("/"), let id = String(path).removingPercentEncoding,
              id.contains("@"), id.utf8.count <= 998,
              !id.unicodeScalars.contains(where: { CharacterSet.controlCharacters.contains($0) }) else { return nil }
        var link = MessageLink(kind: kind, messageID: id)
        func hint(_ name: String, max: Int) -> String? {
            guard let value = c.queryItems?.first(where: { $0.name == name })?.value,
                  !value.isEmpty, value.utf8.count <= max else { return nil }
            return value
        }
        link.account = hint("account", max: 320)
        link.folder = hint("folder", max: 512)
        if let uid = hint("uid", max: 10).flatMap(Int.init), 1...4_294_967_295 ~= uid { link.uid = uid }
        return link
    }

    var query: [URLQueryItem] {
        var items = [URLQueryItem(name: "kind", value: kind.rawValue), .init(name: "id", value: messageID)]
        if let account { items.append(.init(name: "account", value: account)) }
        if let folder { items.append(.init(name: "folder", value: folder)) }
        if let uid { items.append(.init(name: "uid", value: String(uid))) }
        return items
    }
}
