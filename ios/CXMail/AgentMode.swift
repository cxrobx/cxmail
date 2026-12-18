import SwiftUI

struct AgentModeConfig: Decodable, Equatable {
    let enabled: Bool
    let allowlist: [String]
    let repliedThreads: Bool
    let requireActionableForReplied: Bool
    let suppressInitialPush: Bool
    let accounts: [String]
    let maxConcurrent: Int
    let maxDailyRuns: Int
    let timeoutSeconds: Int
    /// Always `approval-required` (the only mode a per-run T3 token can hold); absent from an older Remote.
    var runtimeMode: String? = nil
    /// The settings revision this snapshot was read at. Every write sends it back,
    /// so a change made elsewhere since then is refused instead of overwritten.
    var revision: Int? = nil
}

/// The account scope after toggling one account (N8). An empty list means
/// every active account, so it is only ever chosen explicitly ("All active
/// accounts"): deselecting from "all" narrows to the others, and deselecting
/// the last selected account is refused (nil), never widened to all.
enum AgentModeScope {
    static func toggled(_ current: [String], visible: [String], id: String) -> [String]? {
        let effective = current.isEmpty ? visible : current
        if effective.contains(id) {
            let next = effective.filter { $0 != id }
            return next.isEmpty ? nil : next
        }
        return effective + [id]
    }
}

struct AgentModeAccount: Decodable, Identifiable, Equatable {
    let id: String
    let email: String
}

struct AgentModeRun: Decodable, Identifiable, Equatable {
    let id: String
    let accountId: String
    let folderName: String
    let uid: Int
    let threadKey: String?
    let fromEmail: String?
    let fromName: String?
    let subject: String?
    let triggerReason: String
    let status: String
    let t3ThreadId: String?
    let sessionUrl: String?
    let project: String?
    let summary: String?
    let question: String?
    let draftFolder: String?
    let draftUid: Int?
    let error: String?
    let created: Double
    let finished: Double?

    var messageRef: MessageRef {
        MessageRef(account: accountId, folder: folderName, uid: uid)
    }

    /// The draft's stable logical id; the review resolves it to the current
    /// revision (an older Remote without it offers no draft).
    var draftId: String? = nil

    var reviewDraftId: String? {
        guard let draftFolder, !draftFolder.isEmpty, let draftUid, draftUid > 0 else { return nil }
        return DraftLink.validID(draftId)
    }

    var validatedSessionURL: URL? {
        MailStore.agentSessionURL(sessionUrl)
    }

    var statusLabel: String {
        switch status {
        case "queued": "Queued"
        case "running": "Working"
        case "ready": "Ready"
        case "needs_input": "Needs input"
        case "skipped": "Skipped"
        case "failed": "Failed"
        case "cancelled": "Cancelled"
        default: status.capitalized
        }
    }

    var statusColor: Color {
        switch status {
        case "running": .blue
        case "ready": .green
        case "needs_input": .orange
        case "failed": .red
        default: .secondary
        }
    }
}

struct AgentModeSnapshot: Decodable, Equatable {
    let config: AgentModeConfig
    let activeRuns: Int
    let dailyRuns: Int
    let accounts: [AgentModeAccount]
    let runs: [AgentModeRun]
}

struct AgentModeMessageStatus: Decodable, Equatable {
    let run: AgentModeRun?
    let threadMode: String
}

@MainActor @Observable
final class AgentModeStore {
    var snapshot: AgentModeSnapshot?
    var loading = false
    var updating = false
    var error: String?
    private let api: APIClient

    init(api: APIClient) {
        self.api = api
    }

    func refresh() async {
        guard !api.fixture else { return }
        loading = true
        defer { loading = false }
        do {
            snapshot = try await api.get("/api/agent-mode")
            error = nil
        } catch {
            self.error = error.localizedDescription
        }
    }

    func updateConfig(_ patch: [String: Any]) async {
        guard !api.fixture, !updating else { return }
        updating = true
        defer { updating = false }
        var body = patch
        if let revision = snapshot?.config.revision { body["revision"] = revision }
        do {
            snapshot = try await api.post("/api/agent-mode/config", body: body)
            error = nil
        } catch {
            self.error = error.localizedDescription
            // A stale revision is refused; reload so the toggles show what is really saved.
            if let fresh: AgentModeSnapshot = try? await api.get("/api/agent-mode") { snapshot = fresh }
        }
    }

    func setAllowlist(_ entry: String, allowed: Bool) async -> Bool {
        guard !api.fixture, !updating else { return false }
        updating = true
        defer { updating = false }
        do {
            snapshot = try await api.post("/api/agent-mode/allowlist", body: ["entry": entry, "allowed": allowed])
            error = nil
            return true
        } catch {
            self.error = error.localizedDescription
            return false
        }
    }

    func cancelRun(_ runId: String) async {
        guard !api.fixture else { return }
        do {
            _ = try await api.data("/api/agent-mode/cancel", body: ["run_id": runId])
            await refresh()
        } catch {
            self.error = error.localizedDescription
        }
    }
}

struct AgentModeSettingsView: View {
    @Bindable var store: MailStore
    @State private var agent: AgentModeStore
    @State private var newEntry = ""
    @Environment(\.dismiss) private var dismiss

    init(store: MailStore) {
        self.store = store
        _agent = State(initialValue: AgentModeStore(api: store.api))
    }

    var body: some View {
        MailForm {
            if let snap = agent.snapshot {
                Section {
                    Toggle("Enable Agent Mode", isOn: Binding(
                        get: { snap.config.enabled },
                        set: { value in Task { await agent.updateConfig(["enabled": value]) } }
                    ))
                    .disabled(agent.updating)
                    LabeledContent("Today", value: "\(snap.dailyRuns) / \(snap.config.maxDailyRuns) runs")
                    if snap.activeRuns > 0 {
                        LabeledContent("Running now", value: "\(snap.activeRuns)")
                    }
                } header: {
                    Text("Background agent")
                } footer: {
                    Text("Automatically spins up a T3 / CX Code session in the mapped repo, prepares a reply draft, and notifies you with the outcome or a question. Never sends mail automatically.")
                }

                Section {
                    ForEach(snap.config.allowlist, id: \.self) { entry in
                        HStack {
                            Text(entry)
                            Spacer()
                            Button("Remove", role: .destructive) {
                                Task { _ = await agent.setAllowlist(entry, allowed: false) }
                            }
                        }
                    }
                    TextField("dana@kestrel.example or @kestrel.example", text: $newEntry)
                        .textContentType(.emailAddress)
                        .keyboardType(.emailAddress)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                    Button("Add to allowlist") {
                        let trimmed = newEntry.trimmingCharacters(in: .whitespacesAndNewlines)
                        Task {
                            if await agent.setAllowlist(trimmed, allowed: true) {
                                newEntry = ""
                            }
                        }
                    }
                    .disabled(newEntry.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || agent.updating)
                } header: {
                    Text("Allowlisted senders & domains")
                } footer: {
                    Text("Use an exact email address or @domain.com. Phishing, impersonation, prompt injection, and junk are always blocked.")
                }

                Section {
                    Toggle("Threads I’ve replied to", isOn: Binding(
                        get: { snap.config.repliedThreads },
                        set: { value in Task { await agent.updateConfig(["replied_threads": value]) } }
                    ))
                    if snap.config.repliedThreads {
                        Toggle("Only when actionable", isOn: Binding(
                            get: { snap.config.requireActionableForReplied },
                            set: { value in Task { await agent.updateConfig(["require_actionable_for_replied": value]) } }
                        ))
                    }
                    Toggle("Hold initial email alert while working", isOn: Binding(
                        get: { snap.config.suppressInitialPush },
                        set: { value in Task { await agent.updateConfig(["suppress_initial_push": value]) } }
                    ))
                } header: {
                    Text("Triggers & notifications")
                } footer: {
                    Text("When enabled, you receive the outcome or input-needed notification instead of the initial email alert. Failures fall back to a normal alert.")
                }
                .disabled(agent.updating)

                if !snap.accounts.isEmpty {
                    Section {
                        Toggle("All active accounts", isOn: Binding(
                            get: { snap.config.accounts.isEmpty },
                            set: { all in
                                // Off keeps today's scope as an explicit list.
                                let next = all ? [] : snap.accounts.map(\.id)
                                Task { await agent.updateConfig(["accounts": next]) }
                            }
                        ))
                        ForEach(snap.accounts) { account in
                            let selected = snap.config.accounts.isEmpty || snap.config.accounts.contains(account.id)
                            Toggle(account.email, isOn: Binding(
                                get: { selected },
                                set: { _ in
                                    guard let next = AgentModeScope.toggled(
                                        snap.config.accounts, visible: snap.accounts.map(\.id), id: account.id
                                    ) else {
                                        agent.error = "Keep at least one account selected, or choose All active accounts. To stop Agent Mode, turn it off."
                                        return
                                    }
                                    Task { await agent.updateConfig(["accounts": next]) }
                                }
                            ))
                        }
                    } header: {
                        Text("Account scope")
                    } footer: {
                        Text(snap.config.accounts.isEmpty
                             ? "All active accounts are in scope, including ones added later. Turn an account off to restrict Agent Mode."
                             : "Only selected accounts run Agent Mode. At least one stays selected.")
                    }
                    .disabled(agent.updating)
                }

                Section("Recent activity") {
                    if snap.runs.isEmpty {
                        Text("No Agent Mode sessions yet.")
                            .foregroundStyle(.secondary)
                    } else {
                        ForEach(snap.runs.prefix(15)) { run in
                            VStack(alignment: .leading, spacing: 6) {
                                HStack {
                                    Text(run.statusLabel)
                                        .font(.caption.weight(.semibold))
                                        .foregroundStyle(run.statusColor)
                                    Spacer()
                                    Text(run.triggerReason.replacingOccurrences(of: "_", with: " "))
                                        .font(.caption2)
                                        .foregroundStyle(.secondary)
                                }
                                Text(run.subject ?? "(No subject)")
                                    .font(.subheadline.weight(.medium))
                                    .lineLimit(1)
                                Text(run.fromName ?? run.fromEmail ?? "Unknown sender")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                if let detail = run.question ?? run.summary ?? run.error, !detail.isEmpty {
                                    Text(detail)
                                        .font(.footnote)
                                        .foregroundStyle(.secondary)
                                        .lineLimit(3)
                                }
                                HStack(spacing: 12) {
                                    if let url = run.validatedSessionURL {
                                        Button("Open in CX Code") {
                                            Task { await store.openValidatedSessionURL(url) }
                                        }
                                        .font(.caption.weight(.medium))
                                    }
                                    if let draftId = run.reviewDraftId {
                                        Button("Review Draft") {
                                            dismiss()
                                            store.openDraft(id: draftId)
                                        }
                                        .font(.caption.weight(.medium))
                                    }
                                    if run.status == "queued" || run.status == "running" {
                                        Button("Cancel", role: .destructive) {
                                            Task { await agent.cancelRun(run.id) }
                                        }
                                        .font(.caption)
                                    }
                                }
                                .buttonStyle(.borderless)
                                .padding(.top, 2)
                            }
                            .padding(.vertical, 4)
                        }
                    }
                }
            } else if agent.loading {
                ProgressView("Loading Agent Mode…")
            } else if store.api.fixture {
                Text("Agent Mode requires a connection to CXMail Remote on the Mac mini.")
                    .foregroundStyle(.secondary)
            }

            if let error = agent.error {
                Section {
                    Text(error).foregroundStyle(.red)
                }
            }
        }
        .navigationTitle("Agent Mode")
        .navigationBarTitleDisplayMode(.inline)
        .refreshable { await agent.refresh() }
        .task { await agent.refresh() }
    }
}

struct AgentModeBanner: View {
    let run: AgentModeRun
    let onOpenSession: (URL) -> Void
    let onReviewDraft: (String) -> Void
    var offersDraft: Bool = true

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Image(systemName: run.status == "needs_input" ? "questionmark.circle.fill" : "sparkles")
                    .foregroundStyle(run.statusColor)
                Text("Agent Mode · \(run.statusLabel)")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(run.statusColor)
                Spacer()
            }
            if let text = run.question ?? run.summary ?? run.error, !text.isEmpty {
                Text(text)
                    .font(.subheadline)
                    .foregroundStyle(.primary)
            } else if run.status == "running" || run.status == "queued" {
                Text("Working through this email in T3 / CX Code…")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
            HStack(spacing: 10) {
                if offersDraft, let draft = run.reviewDraftId {
                    Button {
                        onReviewDraft(draft)
                    } label: {
                        Label("Review Draft", systemImage: "paperplane")
                            .font(.caption.weight(.semibold))
                    }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.small)
                }
                if let url = run.validatedSessionURL {
                    Button {
                        onOpenSession(url)
                    } label: {
                        Label("Open in CX Code", systemImage: "arrow.up.forward.app")
                            .font(.caption.weight(.semibold))
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                }
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .padding(.horizontal, 16)
    }
}
