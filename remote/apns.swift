// Native HTTP/2 APNs transport. Credentials never cross argv/stdout.
import Foundation
import CryptoKit

struct Config: Decodable { let keyPath: String; let keyID: String; let teamID: String }
struct Input: Decodable { let token: String; let environment: String; let collapse: String; let payload: Payload }
struct Payload: Codable {
    struct APS: Codable {
        struct Alert: Codable { let title: String; let subtitle: String?; let body: String }
        let alert: Alert; let sound: String; let threadID: String
        var category: String?
        enum CodingKeys: String, CodingKey { case alert, sound, category; case threadID = "thread-id" }
    }
    var aps: APS
    /// An email alert names its message; a campaign alert names its campaign instead.
    let account: String?; let folder: String?; let uid: Int?
    var agentRunID: String?
    var agentStatus: String?
    var sessionURL: String?
    var draftFolder: String?
    var draftUID: Int?
    var draftID: String?
    var campaignID: String?

    enum CodingKeys: String, CodingKey {
        case aps, account, folder, uid
        case agentRunID = "agent_run_id"
        case agentStatus = "agent_status"
        case sessionURL = "session_url"
        case draftFolder = "draft_folder"
        case draftUID = "draft_uid"
        case draftID = "draft_id"
        case campaignID = "campaign_id"
    }

    private static let allowedCategories: Set<String> = [
        "CXMAIL_SMART_MAIL",
        "CXMAIL_AGENT_READY",
        "CXMAIL_AGENT_INPUT",
    ]

    private static func isDraftID(_ id: String) -> Bool {
        id.range(of: "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\\z",
                 options: .regularExpression) != nil
    }

    private static func isSafeT3ID(_ id: Substring) -> Bool {
        // `\z`, not `$`: ICU's `$` also matches before a trailing newline.
        String(id).range(of: "^[A-Za-z0-9][A-Za-z0-9:._-]{0,199}\\z", options: .regularExpression) != nil
    }

    /// Agent Mode outcome pushes carry only an exact T3 thread link, rebuilt
    /// from its two IDs: no `rex://`, query, fragment, port or extra path.
    static func agentSessionURL(_ raw: String?) -> String? {
        let prefix = "https://app.t3.codes/threads/"
        guard let raw, raw.hasPrefix(prefix) else { return nil }
        let parts = raw.dropFirst(prefix.count).split(separator: "/", omittingEmptySubsequences: false)
        guard parts.count == 2, parts.allSatisfy(isSafeT3ID) else { return nil }
        return prefix + parts[0] + "/" + parts[1]
    }

    private static func allowedSessionURL(_ raw: String?) -> String? {
        guard let raw, !raw.isEmpty else { return nil }
        if raw == "rex://" { return raw }
        guard let url = URL(string: raw),
              url.scheme == "https",
              url.host == "app.t3.codes",
              url.path.hasPrefix("/threads/") else { return nil }
        return raw
    }

    private var refersToMail: Bool {
        guard let account, let folder, let uid else { return false }
        return !account.isEmpty && !folder.isEmpty && uid > 0 && uid <= Int(UInt32.max)
    }

    /// The campaign a tap opens. An alert is about one thing, so never beside an email.
    var campaign: String? {
        guard account == nil, folder == nil, uid == nil, let campaignID,
              campaignID.range(of: "^cmp_[0-9a-f]{32}\\z", options: .regularExpression) != nil else { return nil }
        return campaignID
    }

    /// An alert must open something: a complete email reference or a valid campaign.
    var deliverable: Bool { (account != nil && folder != nil && uid != nil) || campaign != nil }

    func forDelivery() -> Payload {
        var payload = self
        payload.campaignID = campaign
        if let requested = aps.category, Self.allowedCategories.contains(requested) {
            payload.aps.category = requested
        } else {
            payload.aps.category = refersToMail ? "CXMAIL_SMART_MAIL" : nil
        }
        payload.sessionURL = agentRunID != nil || payload.aps.category?.hasPrefix("CXMAIL_AGENT_") == true
            ? Self.agentSessionURL(sessionURL)
            : Self.allowedSessionURL(sessionURL)
        // The phone opens a draft only by its stable id (a lowercase UUID); a
        // folder and UID alone could name another draft after a resync.
        if let df = draftFolder, !df.isEmpty, let du = draftUID, du > 0, du <= Int(UInt32.max),
           let id = draftID, Self.isDraftID(id) {
            payload.draftFolder = df
            payload.draftUID = du
            payload.draftID = id
        } else {
            payload.draftFolder = nil
            payload.draftUID = nil
            payload.draftID = nil
        }
        return payload
    }
}
func b64(_ data: Data) -> String {
    data.base64EncodedString().replacingOccurrences(of: "+", with: "-")
        .replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
}

Task {
    do {
        let config = try JSONDecoder().decode(Config.self, from: Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[1])))
        let input = try JSONDecoder().decode(Input.self, from: FileHandle.standardInput.readDataToEndOfFile())
        guard ["development", "production"].contains(input.environment),
              input.token.range(of: "^[0-9a-f]{32,512}\\z", options: .regularExpression) != nil,
              // APNs rejects a collapse id over 64 bytes (BadCollapseId).
              input.payload.deliverable,
              !input.collapse.isEmpty, input.collapse.utf8.count <= 64 else { exit(1) }
        let key = try P256.Signing.PrivateKey(pemRepresentation: String(contentsOfFile: config.keyPath, encoding: .utf8))
        let header = b64(try JSONSerialization.data(withJSONObject: ["alg": "ES256", "kid": config.keyID]))
        let claims = b64(try JSONSerialization.data(withJSONObject: ["iss": config.teamID, "iat": Int(Date().timeIntervalSince1970)]))
        let unsigned = "\(header).\(claims)"
        let jwt = unsigned + "." + b64(try key.signature(for: Data(unsigned.utf8)).rawRepresentation)
        let host = input.environment == "development" ? "api.sandbox.push.apple.com" : "api.push.apple.com"
        var request = URLRequest(url: URL(string: "https://\(host)/3/device/\(input.token)")!)
        request.httpMethod = "POST"; request.timeoutInterval = 20
        request.setValue("bearer \(jwt)", forHTTPHeaderField: "authorization")
        request.setValue("app.cxmail.remote", forHTTPHeaderField: "apns-topic")
        request.setValue("alert", forHTTPHeaderField: "apns-push-type")
        request.setValue("10", forHTTPHeaderField: "apns-priority")
        // A phone that is off for the morning should still learn its campaign stopped.
        let lifetime = input.payload.campaign == nil ? 3600 : 86_400
        request.setValue(String(Int(Date().timeIntervalSince1970) + lifetime), forHTTPHeaderField: "apns-expiration")
        request.setValue(input.collapse, forHTTPHeaderField: "apns-collapse-id")
        request.httpBody = try JSONEncoder().encode(input.payload.forDelivery())
        let (data, response) = try await URLSession.shared.data(for: request)
        guard let http = response as? HTTPURLResponse else { exit(1) }
        let body = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        let result: [String: Any] = ["status": http.statusCode, "reason": body?["reason"] as? String ?? ""]
        print(String(data: try JSONSerialization.data(withJSONObject: result), encoding: .utf8)!)
        exit(0)
    } catch { exit(1) }
}
dispatchMain()
