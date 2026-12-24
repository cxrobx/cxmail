import SwiftUI

struct NeedsMember: Codable, Hashable {
    let sourceId: Int64
    let accountId: String
    let folderName: String
    let uid: Int

    var payload: [String: Any] {
        ["source_id": sourceId, "account_id": accountId, "folder_name": folderName, "uid": uid]
    }
}

enum NeedsMark: String, Decodable {
    case notImportant = "not_important", falsePositive = "false_positive"
    var title: String { self == .notImportant ? "Not important" : "False positive" }
}

struct NeedsHistory: Decodable {
    struct Mark: Decodable, Identifiable {
        let id, account, sender, subject, markedAt: String
        let senderName: String?
        let kind: NeedsMark
        let memberCount: Int
    }
    struct Pattern: Decodable, Identifiable {
        let accountId, account, subject, sender: String
        let marks: Int
        enum State: String, Decodable { case active, suggested, dismissed }
        let state: State
        var id: [String] { [accountId, sender, subject] }
    }
    let marks: [Mark]
    let patterns: [Pattern]
}

struct NeedsUndo: Identifiable {
    let id: String
    let kind: NeedsMark
}

extension MailStore {
    private struct ResultID: Decodable { let ok: Bool; let id: String? }

    private func feedback(_ payload: [String: Any]) async throws -> String? {
        let result: ResultID = try await api.post("/api/needs-you/feedback", body: payload)
        guard result.ok else { throw MailError.unexpected }
        return result.id
    }

    // A single decision may affect many account filters. Only invalidate
    // Needs You caches, and only after the mini confirms the write.
    private func refreshNeeds() async {
        for key in snapshot.lists.keys.filter({ $0.hasPrefix("needs-you|") }) {
            snapshot.lists.removeValue(forKey: key)
            snapshot.listDates?.removeValue(forKey: key)
        }
        persist()
        if tab == .needsYou { await load() }
        // The Needs You load above only republishes for all accounts; refresh the icon's list either way.
        if tab != .needsYou || !account.isEmpty { await MailQuickActions.refresh(api) }
    }

    func markNeeds(_ message: MailMessage, as kind: NeedsMark) async {
        guard !needsBusy, message.needsLane == .needsResponse,
              let members = message.needsMembers, !members.isEmpty else { return }
        needsBusy = true
        defer { needsBusy = false }
        do {
            guard let id = try await feedback(["action": "mark", "kind": kind.rawValue,
                                               "members": members.map(\.payload)]) else { throw MailError.unexpected }
            if tab == .needsYou, selected == message.ref, composer == nil { selected = nil }
            needsUndo = NeedsUndo(id: id, kind: kind)
            await refreshNeeds()
        } catch {
            mutationFeedback = friendly(error)
            if tab == .needsYou { await load() }
        }
    }

    func restoreNeeds(_ id: String) async throws {
        guard !needsBusy else { return }
        needsBusy = true
        defer { needsBusy = false }
        _ = try await feedback(["action": "restore", "id": id])
        if needsUndo?.id == id { needsUndo = nil }
        await refreshNeeds()
    }

    enum NeedsDecision: String { case apply, dismiss, remove }
    func decideNeeds(_ pattern: NeedsHistory.Pattern, _ decision: NeedsDecision) async throws {
        guard !needsBusy else { return }
        needsBusy = true
        defer { needsBusy = false }
        _ = try await feedback(["action": "rule", "account_id": pattern.accountId,
                                "sender": pattern.sender, "subject": pattern.subject, "decision": decision.rawValue])
        await refreshNeeds()
    }
}

struct NeedsMenu: View {
    let store: MailStore
    let message: MailMessage
    var body: some View {
        Menu {
            Button("Not important", systemImage: "arrow.down") {
                Task { await store.markNeeds(message, as: .notImportant) }
            }
            Button("False positive", systemImage: "nosign") {
                Task { await store.markNeeds(message, as: .falsePositive) }
            }
            Divider()
            Button("Tune Needs You", systemImage: "slider.horizontal.3") { store.showNeedsSettings = true }
        } label: {
            Image(systemName: "ellipsis").frame(width: 44, height: 44).contentShape(Rectangle())
        }
        .buttonStyle(.borderless)
        .accessibilityLabel("Needs You options")
        .accessibilityIdentifier("needsOptions-\(message.uid)")
        .disabled(store.needsBusy)
    }
}

struct NeedsSettings: View {
    let store: MailStore
    enum Tab: String, CaseIterable { case marked = "Marked", suggestions = "Suggestions", rules = "Rules" }
    @State private var tab = Tab.marked
    @State private var history: NeedsHistory?
    @State private var current: [MailMessage] = []
    @State private var errorText: String?
    @State private var loading = false
    @State private var revision = 0

    var body: some View {
        MailForm {
            Section {
                Picker("Feedback", selection: $tab) {
                    ForEach(Tab.allCases, id: \.self) { Text($0.rawValue).tag($0) }
                }.pickerStyle(.segmented)
            } footer: { Text("Shared with your Mac mini. Your inbox stays unchanged.") }
            if let errorText {
                Section {
                    Text(errorText)
                    Button("Refresh") { Task { await load() } }
                }
            }
            if loading || store.needsBusy { ProgressView() }
            if let history {
                switch tab {
                case .marked:
                    Section {
                        if history.marks.isEmpty { Text("No marks yet. Use ••• beside a request to give feedback.").foregroundStyle(.secondary) }
                        ForEach(history.marks) { mark in
                            VStack(alignment: .leading, spacing: 5) {
                                Text((mark.senderName ?? mark.sender) + (mark.memberCount > 1 ? " ×\(mark.memberCount)" : "")).font(.headline)
                                Text(mark.subject.isEmpty ? "(No subject)" : mark.subject).font(.subheadline)
                                Text("\(mark.kind.title) · \(mark.account)").font(.footnote).foregroundStyle(.secondary)
                                if let date = try? Date(mark.markedAt, strategy: .iso8601.time(includingFractionalSeconds: true)) {
                                    Text(date, style: .date).font(.caption).foregroundStyle(.secondary)
                                }
                                Button("Restore") { change { try await store.restoreNeeds(mark.id) } }
                                    .accessibilityIdentifier("restoreNeedsMark")
                            }
                        }
                    } footer: { Text("Restore brings back messages that still qualify. Active rules continue to apply.") }
                case .suggestions:
                    patterns(history.patterns.filter { $0.state == .suggested }, suggested: true)
                    Section("Suggested by CX Mail") {
                        if current.isEmpty { Text("No current requests.").foregroundStyle(.secondary) }
                        ForEach(current) { item in
                            VStack(alignment: .leading, spacing: 5) {
                                Text(item.sender).font(.headline)
                                Text(item.subject).font(.subheadline)
                                Text(item.needsReason ?? item.needsEvidence ?? "").font(.footnote).foregroundStyle(.secondary)
                            }
                        }
                    }
                case .rules:
                    patterns(history.patterns.filter { $0.state != .suggested }, suggested: false)
                }
            }
        }
        .buttonStyle(.borderless)
        .disabled(store.needsBusy || loading)
        .navigationTitle("Needs You").navigationBarTitleDisplayMode(.inline)
        .task { await load() }
        .refreshable { await load() }
    }

    private func patterns(_ rows: [NeedsHistory.Pattern], suggested: Bool) -> some View {
        Section {
            if rows.isEmpty {
                Text(suggested ? "Two separate marks on the same system alert can suggest a rule. A group counts once." : "No rules yet.")
                    .foregroundStyle(.secondary)
            }
            ForEach(rows) { row in
                VStack(alignment: .leading, spacing: 6) {
                    Text(suggested ? "Hide matching system alerts?" : row.state == .active ? "Hide matching alerts" : "Dismissed suggestion").font(.headline)
                    Text(row.subject).font(.subheadline)
                    Text("\(row.account) · \(row.sender)").font(.footnote).foregroundStyle(.secondary)
                    if suggested {
                        Text("Marked \(row.marks) times").font(.footnote).foregroundStyle(.secondary)
                        HStack {
                            Button("Dismiss") { change { try await store.decideNeeds(row, .dismiss) } }
                            Spacer()
                            Button("Apply rule") { change { try await store.decideNeeds(row, .apply); tab = .rules } }
                                .fontWeight(.semibold)
                        }
                    } else {
                        Button(row.state == .active ? "Remove" : "Allow suggestion") {
                            change { try await store.decideNeeds(row, .remove) }
                        }
                    }
                }
            }
        } footer: {
            if !rows.isEmpty { Text("Only system alerts matching this account, sender and subject are affected. Starred mail and direct replies stay visible.") }
        }
    }

    private func change(_ action: @escaping @MainActor () async throws -> Void) {
        Task {
            do { try await action(); await load() }
            catch { errorText = store.friendly(error) }
        }
    }

    private func load() async {
        revision += 1
        let token = revision
        loading = true
        defer { if token == revision { loading = false } }
        do {
            let data: NeedsHistory = try await store.api.get("/api/needs-you/history")
            guard token == revision else { return }
            history = data
            errorText = nil
            let messages: [MailMessage] = try await store.api.get("/api/needs-you")
            guard token == revision else { return }
            current = messages.filter { $0.needsLane == .needsResponse }
        } catch {
            if token == revision && !MailStore.isCancellation(error) { errorText = store.friendly(error) }
        }
    }
}
