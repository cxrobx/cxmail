import SwiftUI
import UIKit

/// Home Screen quick actions (press and hold the CXMail icon): the top three
/// "Needs my response" emails, then "All Needs You (N)". iOS only shows what the
/// app last published, so the list is refreshed on every Needs You load, when the
/// app becomes active, and when an alert arrives while it is open.
enum MailQuickActions {
    static let messageType = "app.cxmail.remote.needs-you.message"
    static let allType = "app.cxmail.remote.needs-you.all"
    static let maxMessages = 3

    enum Route: Equatable {
        case message(MessageRef)
        case needsYou
    }

    /// One shortcut, as plain values so it can be unit tested without UIKit.
    struct Item: Equatable {
        var type: String
        var title: String
        var subtitle: String?
        var symbol: String
        var ref: MessageRef?
    }

    /// Needs You rows with no lane are treated as "needs response", as the list view does.
    static func items(from rows: [MailMessage]) -> [Item] {
        var seen = Set<String>()
        let needs = rows.filter { ($0.needsLane ?? .needsResponse) == .needsResponse && seen.insert($0.id).inserted }
        guard !needs.isEmpty else {
            return [Item(type: allType, title: "You’re caught up", subtitle: "Nothing needs your response", symbol: "checkmark.circle", ref: nil)]
        }
        let top = needs.prefix(maxMessages).map { message in
            let subject = message.subject.trimmingCharacters(in: .whitespacesAndNewlines)
            return Item(type: messageType, title: message.sender,
                        subtitle: subject.isEmpty ? "(No subject)" : subject,
                        symbol: "envelope.badge", ref: message.ref)
        }
        return top + [Item(type: allType, title: "All Needs You (\(needs.count))", subtitle: nil, symbol: "checklist", ref: nil)]
    }

    static func route(type: String, userInfo: [String: NSSecureCoding]?) -> Route? {
        switch type {
        case allType: return .needsYou
        case messageType:
            guard let account = userInfo?["account"] as? String, let folder = userInfo?["folder"] as? String,
                  let uid = (userInfo?["uid"] as? NSNumber)?.intValue,
                  !account.isEmpty, !folder.isEmpty, uid > 0 else { return nil }
            return .message(MessageRef(account: account, folder: folder, uid: uid))
        default: return nil
        }
    }

    @MainActor static func publish(_ rows: [MailMessage]) {
        UIApplication.shared.shortcutItems = items(from: rows).map { item in
            var info: [String: NSSecureCoding]?
            if let ref = item.ref {
                info = ["account": ref.account as NSString, "folder": ref.folder as NSString, "uid": NSNumber(value: ref.uid)]
            }
            return UIApplicationShortcutItem(type: item.type, localizedTitle: item.title, localizedSubtitle: item.subtitle,
                                             icon: UIApplicationShortcutIcon(systemImageName: item.symbol), userInfo: info)
        }
    }

    /// Refetches the all-account Needs You queue and republishes. Failures keep the last list.
    @MainActor static func refresh(_ api: APIClient) async {
        #if DEBUG
        if api.fixture && !ProcessInfo.processInfo.arguments.contains("--quick-actions") { return }
        #endif
        guard let rows: [MailMessage] = try? await api.get("/api/needs-you") else { return }
        publish(rows)
    }

    /// A shortcut the user tapped, cold launch or warm.
    @MainActor static func handle(_ item: UIApplicationShortcutItem) -> Bool {
        guard let route = route(type: item.type, userInfo: item.userInfo) else { return false }
        QuickActionRouter.shared.pending = route
        return true
    }
}

/// Holds a tapped shortcut until RootView is on screen to act on it.
@MainActor @Observable
final class QuickActionRouter {
    static let shared = QuickActionRouter()
    var pending: MailQuickActions.Route?
}

/// SwiftUI has no hook for a quick action on a running app; the scene delegate does.
final class QuickActionSceneDelegate: NSObject, UIWindowSceneDelegate {
    func windowScene(_ windowScene: UIWindowScene, performActionFor shortcutItem: UIApplicationShortcutItem,
                     completionHandler: @escaping (Bool) -> Void) {
        completionHandler(MainActor.assumeIsolated { MailQuickActions.handle(shortcutItem) })
    }
}
