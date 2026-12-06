import Foundation
import Observation

/// Pending scheduled-send proposals, kept apart from MailStore so badge
/// refreshes never invalidate the mailbox. Approve and reject are human
/// decisions: one request each, never retried automatically.
@MainActor @Observable
final class SendProposalsStore {
    let api: APIClient
    /// The Scheduled sends sheet opened by a `cxmail://send-proposal/<id>` link.
    var presented = false
    /// A proposal to push on open (deep link), consumed by the Scheduled sends screen.
    var focus: String?

    var pending: [SendProposal] = []
    var listState: LoadState = .idle
    var details: [String: SendProposal] = [:]
    var detailStates: [String: LoadState] = [:]
    /// The outcome of an approval made on this screen, shown until it is closed.
    var outcomes: [String: SendProposalOutcome] = [:]
    /// An approve/reject is in flight: the sheet can't be swiped away.
    var mutating = false

    init(api: APIClient) { self.api = api }

    var pendingCount: Int { pending.count }

    func open(_ id: String? = nil) {
        focus = id
        presented = true
    }

    /// The freshest copy the phone has: the detail, else the list row.
    func proposal(_ id: String) -> SendProposal? { details[id] ?? pending.first { $0.id == id } }

    func friendly(_ error: Error) -> String {
        if error is URLError { return "Can’t reach the mini. Check Tailscale and that CXMail is running." }
        return error.localizedDescription
    }
    private static func cancelled(_ error: Error) -> Bool {
        error is CancellationError || (error as? URLError)?.code == .cancelled
    }

    func load() async {
        if pending.isEmpty { listState = .loading }
        do {
            pending = try await api.get("/api/send-proposals", query: [.init(name: "status", value: "pending")])
            listState = .loaded
        } catch {
            if Self.cancelled(error) { listState = pending.isEmpty ? .idle : .loaded }
            else { listState = .failed(friendly(error)) }
        }
    }

    /// Quiet refresh for the Drafts badge; failures keep the last count.
    func refreshBadge() async {
        guard let list: [SendProposal] = try? await api.get("/api/send-proposals", query: [.init(name: "status", value: "pending")]) else { return }
        pending = list
        if listState == .idle { listState = .loaded }
    }

    func loadDetail(_ id: String) async {
        detailStates[id] = .loading
        do {
            let detail: SendProposal = try await api.get("/api/send-proposal", query: [.init(name: "id", value: id)])
            details[id] = detail
            detailStates[id] = .loaded
            if !detail.isPending { pending.removeAll { $0.id == id } }
        } catch {
            if Self.cancelled(error) { detailStates[id] = details[id] == nil ? .idle : .loaded }
            else { detailStates[id] = .failed(friendly(error)) }
        }
    }

    /// The approval body: the `proposal_sha256` of the proposal on screen,
    /// echoed byte for byte, and the unticked positions in order.
    static func approvalBody(for shown: SendProposal, skipped: Set<Int>) -> [String: Any] {
        ["proposal_id": shown.id,
         "proposal_sha256": shown.proposalSha256,
         "reject_positions": skipped.sorted()]
    }

    /// Approves exactly the proposal that was shown. A refusal (changed,
    /// decided or expired) throws; the caller reloads instead of resending.
    @discardableResult
    func approve(_ shown: SendProposal, skipped: Set<Int>) async throws -> SendProposalOutcome {
        mutating = true; defer { mutating = false }
        let outcome: SendProposalOutcome = try await api.post("/api/send-proposals/approve",
                                                              body: Self.approvalBody(for: shown, skipped: skipped))
        outcomes[shown.id] = outcome
        details[shown.id] = outcome.proposal
        pending.removeAll { $0.id == shown.id }
        await refreshBadge()
        return outcome
    }

    func reject(_ shown: SendProposal) async throws {
        mutating = true; defer { mutating = false }
        let proposal: SendProposal = try await api.post("/api/send-proposals/reject", body: ["proposal_id": shown.id])
        details[shown.id] = proposal
        pending.removeAll { $0.id == shown.id }
        await refreshBadge()
    }
}
