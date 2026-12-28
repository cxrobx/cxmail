import Foundation
import Observation

enum LoadState: Equatable {
    case idle, loading, loaded, failed(String)
    var error: String? { if case .failed(let message) = self { message } else { nil } }
}

/// Campaign state, kept apart from MailStore so list refreshes and toggles
/// never invalidate the mailbox. Approval and resume are human actions: every
/// mutation is one request, never retried automatically.
@MainActor @Observable
final class CampaignsStore {
    let api: APIClient
    var presented = false
    /// Single source of navigation for both the compact stack and the wide split.
    var path: [CampaignRoute] = []

    var campaigns: [CampaignSummary] = []
    var listState: LoadState = .idle
    var settings: CampaignSettings?
    var settingsState: LoadState = .idle
    var details: [String: CampaignDetail] = [:]
    var detailStates: [String: LoadState] = [:]
    /// Accounts whose sender switch is waiting on the mini.
    var pendingSenders: Set<String> = []
    /// An approve/resume/pause/stop is in flight: the sheet can't be swiped away.
    var mutating = false
    /// The one email open for editing, over whichever campaign screen asked for it.
    var editing: EditedCampaignEmail?
    /// Goes up when an email changed, so a review showing the old words reloads.
    var emailsChanged = 0
    let memory: CampaignMemory

    init(api: APIClient, memory: CampaignMemory? = nil) {
        self.api = api
        self.memory = memory ?? CampaignMemory()
    }

    var attentionCount: Int { campaigns.filter(\.needsAttention).count }
    var sections: [(CampaignSection, [CampaignSummary])] {
        let grouped = Dictionary(grouping: campaigns, by: \.section)
        return CampaignSection.allCases.compactMap { section in
            guard let rows = grouped[section], !rows.isEmpty else { return nil }
            return (section, rows)
        }
    }

    func open(_ path: [CampaignRoute] = []) {
        self.path = path
        presented = true
    }

    func friendly(_ error: Error) -> String {
        if error is URLError { return "Can’t reach the mini. Check Tailscale and that CXMail is running." }
        return error.localizedDescription
    }
    private static func cancelled(_ error: Error) -> Bool {
        error is CancellationError || (error as? URLError)?.code == .cancelled
    }

    /// Campaign list and settings. The settings request failing never hides the list.
    func load() async {
        listState = .loading
        if settings == nil { settingsState = .loading }
        async let list: [CampaignSummary] = api.get("/api/campaigns")
        async let setup: CampaignSettings = api.get("/api/campaign-settings")
        do {
            campaigns = try await list
            listState = .loaded
        } catch {
            if Self.cancelled(error) { listState = campaigns.isEmpty ? .idle : .loaded }
            else { listState = .failed(friendly(error)) }
        }
        do { settings = try await setup; settingsState = .loaded }
        catch { if !Self.cancelled(error) { settingsState = .failed(friendly(error)) } }
    }

    /// Quiet refresh for the mailbox badge; failures leave the last count.
    func refreshBadge() async {
        guard let list: [CampaignSummary] = try? await api.get("/api/campaigns") else { return }
        campaigns = list
        if listState == .idle { listState = .loaded }
    }

    func loadSettings() async {
        if settings == nil { settingsState = .loading }
        do { settings = try await api.get("/api/campaign-settings"); settingsState = .loaded }
        catch { if !Self.cancelled(error) { settingsState = .failed(friendly(error)) } }
    }

    func loadDetail(_ id: String) async {
        detailStates[id] = .loading
        do {
            let detail: CampaignDetail = try await api.get("/api/campaign", query: [.init(name: "id", value: id)])
            details[id] = detail
            detailStates[id] = .loaded
            if let index = campaigns.firstIndex(where: { $0.id == id }) { campaigns[index] = detail.summary }
        } catch {
            if Self.cancelled(error) { detailStates[id] = details[id] == nil ? .idle : .loaded }
            else { detailStates[id] = .failed(friendly(error)) }
        }
    }

    func preview(_ id: String) async throws -> CampaignPreview {
        try await api.get("/api/campaign-preview", query: [.init(name: "id", value: id), .init(name: "samples", value: "1")])
    }

    func approveChanges(_ change: CampaignChange) async throws {
        guard let plan = change.plan, let preview = change.preview,
              change.valid(for: change.campaignId), preview.blockers?.isEmpty == true else {
            throw MailError.unexpected
        }
        try await review(preview, mode: .approve, applyingPlan: !plan.staged)
    }

    /// Sends exactly the fingerprints of the preview the person was shown.
    func review(_ preview: CampaignPreview, mode: CampaignReviewMode, applyingPlan: Bool = false) async throws {
        guard !mutating, let prints = preview.fingerprints else { throw MailError.unexpected }
        var body: [String: Any] = ["campaign_id": preview.campaignId, "steps_sha256": prints.steps, "list_sha256": prints.list,
                                   "terms_sha256": prints.terms]
        if mode == .approve, let version = preview.reviewSha256 {
            guard CampaignFormat.isDigest(version) else { throw MailError.unexpected }
            body["review_sha256"] = version
        }
        mutating = true; defer { mutating = false }
        if mode == .approve {
            struct ApprovalReceipt: Decodable {
                let campaignId, stepsSha256, listSha256: String
            }
            let receipt: ApprovalReceipt = try await api.post(applyingPlan ? "/api/campaigns/approve-changes" : "/api/campaigns/approve", body: body)
            guard receipt.campaignId == preview.campaignId, receipt.stepsSha256 == prints.steps,
                  receipt.listSha256 == prints.list else { throw MailError.unexpected }
        } else {
            _ = try await api.data("/api/campaigns/resume", body: body)
        }
        await afterMutation(preview.campaignId)
    }

    func pause(_ id: String) async throws {
        mutating = true; defer { mutating = false }
        _ = try await api.data("/api/campaigns/pause", body: ["campaign_id": id, "reason": "remote_pause"])
        await afterMutation(id)
    }

    /// Sets, moves or clears (nil) the planned start date. The phone is a
    /// person, so it may bring the date earlier or clear it.
    func setStartDate(_ id: String, _ day: Date?) async throws {
        mutating = true; defer { mutating = false }
        let value: Any = day.map(CampaignFormat.startDayString) ?? NSNull()
        _ = try await api.data("/api/campaigns/start-date", body: ["campaign_id": id, "start_date": value])
        await afterMutation(id)
    }

    /// Prints or hides the postal address line in this campaign's emails.
    func setShowsAddress(_ id: String, _ show: Bool) async throws {
        mutating = true; defer { mutating = false }
        _ = try await api.data("/api/campaigns/mailing-address", body: ["campaign_id": id, "show": show])
        await afterMutation(id)
    }

    /// Releases one email the check held, bound to the words that were on screen.
    /// The campaign still needs its own approval before anything sends.
    func sendAnyway(_ id: String, _ email: CampaignEmailCheck.Email) async throws {
        guard !mutating, email.canAllow, CampaignFormat.isDigest(email.contentSha256) else { throw MailError.unexpected }
        mutating = true; defer { mutating = false }
        _ = try await api.data("/api/campaigns/send-anyway", body: [
            "campaign_id": id, "recipient_id": email.recipientId, "content_sha256": email.contentSha256])
        await afterMutation(id)
    }

    func openEmail(_ item: EditedCampaignEmail) async throws -> CampaignEmail {
        let email: CampaignEmail = try await api.get("/api/campaign-email", query: [
            .init(name: "id", value: item.campaignID), .init(name: "recipient", value: String(item.recipientID))])
        guard email.campaignId == item.campaignID, email.recipientId == item.recipientID else { throw MailError.unexpected }
        return email
    }

    /// Saves one person's email, bound to everything that was on screen. On an approved campaign this approves the new words for that person.
    func saveEmail(_ shown: CampaignEmail, parts: [String: String]) async throws -> CampaignEmail {
        guard !mutating, shown.blocked == nil, CampaignFormat.isDigest(shown.revision) else { throw MailError.unexpected }
        mutating = true; defer { mutating = false }
        let saved: CampaignEmail = try await api.post("/api/campaigns/edit-email", body: [
            "campaign_id": shown.campaignId, "recipient_id": shown.recipientId, "revision": shown.revision, "parts": parts])
        await afterMutation(shown.campaignId)
        emailsChanged += 1
        return saved
    }

    /// Keeps the email as it is and drops the suggestion that was on screen.
    func discardEdit(_ shown: CampaignEmail) async throws {
        guard !mutating, CampaignFormat.isDigest(shown.revision) else { throw MailError.unexpected }
        mutating = true; defer { mutating = false }
        _ = try await api.data("/api/campaigns/discard-edit", body: [
            "campaign_id": shown.campaignId, "recipient_id": shown.recipientId, "revision": shown.revision])
        await afterMutation(shown.campaignId)
        emailsChanged += 1
    }

    /// This person gets nothing from the campaign. Everyone else's emails stay as approved.
    func leaveOut(_ shown: CampaignEmail) async throws {
        guard !mutating, CampaignFormat.isDigest(shown.revision) else { throw MailError.unexpected }
        mutating = true; defer { mutating = false }
        _ = try await api.data("/api/campaigns/leave-out", body: [
            "campaign_id": shown.campaignId, "recipient_id": shown.recipientId, "revision": shown.revision])
        await afterMutation(shown.campaignId)
        emailsChanged += 1
    }

    func stop(_ id: String) async throws {
        mutating = true; defer { mutating = false }
        _ = try await api.data("/api/campaigns/stop", body: ["campaign_id": id])
        await afterMutation(id)
    }

    /// Deletes a campaign that never sent anything, then leaves its screens:
    /// every route for it is popped, so both the stack and the split land on the list.
    func delete(_ id: String) async throws {
        mutating = true; defer { mutating = false }
        _ = try await api.data("/api/campaigns/delete", body: ["campaign_id": id])
        path.removeAll { $0.campaignID == id }
        campaigns.removeAll { $0.id == id }
        details[id] = nil
        detailStates[id] = nil
        await refreshBadge()
    }

    private func afterMutation(_ id: String) async {
        await loadDetail(id)
        await refreshBadge()
    }

    /// Optimistic switch. Returns a notice for the footer, or throws after rolling back.
    @discardableResult
    func setSender(_ account: CampaignSenderAccount, enabled: Bool) async throws -> CampaignSenderChange {
        guard !pendingSenders.contains(account.id) else { throw CancellationError() }
        pendingSenders.insert(account.id)
        defer { pendingSenders.remove(account.id) }
        apply(account.id, enabled)
        do {
            let change: CampaignSenderChange = try await api.post("/api/campaign-settings/sender", body: ["account_id": account.id, "enabled": enabled])
            apply(account.id, change.campaignSender)
            if (change.pausedCampaigns ?? 0) > 0 { await refreshBadge() }
            return change
        } catch {
            apply(account.id, !enabled)
            throw error
        }
    }
    private func apply(_ id: String, _ on: Bool) {
        guard var current = settings, var accounts = current.accounts,
              let index = accounts.firstIndex(where: { $0.id == id }) else { return }
        accounts[index].campaignSender = on
        current.accounts = accounts
        settings = current
    }

    func savePostalAddress(_ address: String) async throws -> String? {
        let result: CampaignPostalAddress = try await api.post("/api/campaign-settings/postal-address", body: ["address": address])
        if var current = settings { current.postalAddress = result.postalAddress; settings = current }
        return result.postalAddress
    }
}
