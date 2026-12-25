import SwiftUI

// MARK: - Models (shapes from `cxmail-db/src/db/campaigns/edits.rs`)

/// What the owner's check said about one exact wording. Nil when no check is in use.
struct CampaignWordsCheck: Decodable, Hashable {
    var state: String
    var reasons: [String]

    var sentence: String {
        let text = reasons.joined(separator: "; ")
        let why = text.prefix(1).uppercased() + text.dropFirst()
        switch state {
        case "passed": return "Passed the email check."
        case "allowed": return "You chose to send this anyway." + (why.isEmpty ? "" : " \(why).")
        case "held": return "Held by the email check, so it won’t send. \(why)."
        default: return "Not checked yet. It won’t send until it is."
        }
    }
    /// It will not send as it is.
    var stops: Bool { state != "passed" && state != "allowed" }
}

/// An edit an agent suggested to one person's email. The email waits until somebody decides.
struct CampaignSuggestedEdit: Decodable, Hashable, Identifiable {
    var recipientId: Int
    var email, subject: String
    var stale: Bool
    var check: CampaignWordsCheck?
    var id: Int { recipientId }
}

/// One person's email: the parts written for them, and the text around those.
struct CampaignEmail: Decodable, Hashable {
    struct Part: Decodable, Hashable {
        var name, value: String
        /// It is in a subject line.
        var singleLine: Bool
    }
    struct Step: Decodable, Hashable {
        var stepOrder: Int
        /// Nil: a reply to the first email.
        var subject: String?
        var body: String
    }
    struct Suggestion: Decodable, Hashable {
        var parts: [String: String]
        /// Written for an older version of the email, so it can only be discarded.
        var stale: Bool
        var check: CampaignWordsCheck?
    }
    struct Rendered: Hashable, Identifiable {
        var id: Int
        var title, subject, body: String
    }
    var campaignId, campaignName: String
    var recipientId: Int
    var email: String
    /// Saving approves the new words for this person, because the campaign is approved.
    var approved: Bool
    /// Why it can't be edited, ready to show.
    var blocked: String?
    var parts: [Part]
    var steps: [Step]
    /// Everything on this screen, for a save or a discard to give back.
    var revision: String
    var check: CampaignWordsCheck?
    var suggestion: Suggestion?

    var values: [String: String] { Dictionary(parts.map { ($0.name, $0.value) }, uniquingKeysWith: { first, _ in first }) }

    /// Spaces and line breaks around a part are dropped on the mini, so they are no change.
    func differs(_ text: [String: String]) -> Bool {
        parts.contains { Self.trimmed(text[$0.name] ?? "") != $0.value }
    }
    static func trimmed(_ text: String) -> String { text.trimmingCharacters(in: .whitespacesAndNewlines) }

    /// One pass, so text somebody types can't be read as another placeholder.
    static func fill(_ text: String, _ parts: [String: String]) -> String {
        text.replacing(#/\{\{\s*(\w+)\s*\}\}/#) { parts[String($0.1)].map(trimmed) ?? String($0.0) }
    }
    private func title(_ index: Int) -> String {
        index == 0 ? "First email" : steps.count > 2 ? "Follow-up \(index)" : "Follow-up"
    }
    /// "subject_line" reads as "Subject line". A part that is a whole email says which.
    func label(_ name: String) -> String {
        if let index = steps.firstIndex(where: { Self.trimmed($0.body) == "{{\(name)}}" }) { return title(index) }
        let words = name.split(separator: "_").map { $0 == "url" ? "link" : String($0) }.joined(separator: " ")
        return words.prefix(1).uppercased() + words.dropFirst()
    }
    func rendered(_ text: [String: String]) -> [Rendered] {
        let first = Self.fill(steps.first?.subject ?? "", text)
        let reply = first.lowercased().hasPrefix("re:") ? first : "Re: \(first)"
        return steps.enumerated().map { index, step in
            Rendered(id: step.stepOrder, title: title(index),
                     subject: step.subject.map { Self.fill($0, text) } ?? reply,
                     body: Self.fill(step.body, text))
        }
    }
}

/// Which email the edit sheet shows.
struct EditedCampaignEmail: Hashable, Identifiable {
    var campaignID: String
    var recipientID: Int
    var id: Self { self }
}

// MARK: - Buttons and the list of suggested edits

struct EditCampaignEmailButton: View {
    let store: CampaignsStore
    let campaignID: String
    let recipientID: Int
    let email: String
    /// The same person can be on screen twice: held, and in the list of recipients.
    var identifier = "editEmail"

    var body: some View {
        Button { store.editing = .init(campaignID: campaignID, recipientID: recipientID) } label: {
            Text("Edit").frame(minWidth: 44, minHeight: 44).contentShape(.rect)
        }
        .buttonStyle(.borderless)
        .disabled(store.mutating)
        .accessibilityLabel("Edit the email to \(email)")
        .accessibilityIdentifier("\(identifier)-\(recipientID)")
    }
}

/// Each of these emails waits for a person. Everyone else's keeps sending.
struct CampaignSuggestedEditsSection: View {
    let store: CampaignsStore
    let campaignID: String
    let edits: [CampaignSuggestedEdit]?

    var body: some View {
        if let edits, !edits.isEmpty {
            Section {
                ForEach(edits) { edit in
                    Button { store.editing = .init(campaignID: campaignID, recipientID: edit.recipientId) } label: {
                        HStack(spacing: 12) {
                            VStack(alignment: .leading, spacing: 4) {
                                Text(verbatim: edit.subject.isEmpty ? "The email changed since" : edit.subject)
                                    .font(.subheadline.weight(.semibold)).foregroundStyle(Color.primary)
                                Text(verbatim: edit.email).font(.footnote)
                                if let status = edit.stale ? "Out of date" : edit.check?.sentence {
                                    Text(verbatim: status).font(.footnote)
                                }
                            }
                            .foregroundStyle(.secondary)
                            Spacer(minLength: 0)
                            Text("Review").foregroundStyle(Color.accentColor)
                        }
                        .frame(minHeight: 44)
                        .contentShape(.rect)
                    }
                    .buttonStyle(.plain)
                    .accessibilityElement(children: .combine)
                    .accessibilityIdentifier("suggestedEdit-\(edit.id)")
                }
            } header: { Text("Suggested edits") } footer: {
                Text(edits.count == 1 ? "This email waits until you decide. Everyone else’s is unaffected."
                     : "These emails wait until you decide. Everyone else’s are unaffected.")
            }
        }
    }
}

// MARK: - The edit sheet

struct CampaignEmailSheet: View {
    let store: CampaignsStore
    let item: EditedCampaignEmail
    @Environment(\.dismiss) private var dismiss
    @State private var email: CampaignEmail?
    /// What they typed. Nil until they start, or choose to change a suggestion.
    @State private var draft: [String: String]?
    @State private var saving = false
    @State private var error: String?
    /// Saved, and the check won't let it send as it is.
    @State private var savedButStopped = false
    @State private var confirmDiscard = false
    @State private var savedTick = 0

    private var suggestion: CampaignEmail.Suggestion? { email?.suggestion }
    private var reviewing: Bool {
        guard let email, let suggestion else { return false }
        return !suggestion.stale && draft == nil && email.blocked == nil
    }
    private var text: [String: String] {
        draft ?? (reviewing ? suggestion?.parts : nil) ?? email?.values ?? [:]
    }
    private var changed: Bool { draft.map { email?.differs($0) == true } ?? false }

    var body: some View {
        NavigationStack {
            MailForm {
                if let error {
                    Section {
                        Label(error, systemImage: "exclamationmark.circle").foregroundStyle(.red)
                            .accessibilityIdentifier("campaignEmailError")
                        Button(email == nil ? "Try again" : "Open the latest version") { Task { await load() } }
                    }
                }
                if let email { content(email) }
                else if error == nil {
                    Section {
                        ForEach(0..<4, id: \.self) { _ in
                            LabeledContent("Placeholder", value: "00000").redacted(reason: .placeholder)
                        }
                    }
                    .accessibilityHidden(true)
                }
            }
            .navigationTitle(reviewing ? "Suggested edit" : "Edit email")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(changed || reviewing ? "Cancel" : "Close") { if changed { confirmDiscard = true } else { dismiss() } }
                        .disabled(saving)
                        .accessibilityIdentifier("closeCampaignEmail")
                        .confirmationDialog("Discard your changes?", isPresented: $confirmDiscard, titleVisibility: .visible) {
                            Button("Discard changes", role: .destructive) { dismiss() }
                                .accessibilityIdentifier("discardTypedChanges")
                            Button("Keep editing", role: .cancel) { }
                        }
                }
                if let email, email.blocked == nil, !reviewing {
                    ToolbarItem(placement: .confirmationAction) {
                        if saving { ProgressView().accessibilityLabel(email.check == nil ? "Saving" : "Saving and checking") }
                        else {
                            Button("Save") { Task { await save(email) } }
                                .disabled(!changed)
                                .accessibilityIdentifier("saveCampaignEmail")
                        }
                    }
                }
            }
            .interactiveDismissDisabled(saving || changed)
            .scrollDismissesKeyboard(.interactively)
        }
        .mailAppearance()
        .task { if email == nil { await load() } }
        .sensoryFeedback(.success, trigger: savedTick)
    }

    @ViewBuilder private func content(_ email: CampaignEmail) -> some View {
        Section {
            LabeledContent("To") { Text(verbatim: email.email).textSelection(.enabled) }
            LabeledContent("Campaign") { Text(verbatim: email.campaignName) }
        }
        if let blocked = email.blocked { notice(blocked, "lock") }
        if savedButStopped, let check = email.check {
            notice("Saved. " + check.sentence, "exclamationmark.shield").accessibilityIdentifier("savedButStopped")
        }
        if let suggestion, suggestion.stale {
            notice("The email changed after an edit was suggested, so that suggestion can’t be used. Discard it, or save your own change.", "clock.badge.exclamationmark")
            Section { discardButton }
        } else if suggestion != nil, email.blocked != nil {
            Section { discardButton }
        } else if suggestion != nil, !reviewing {
            notice("Saving your version replaces the suggested edit.", "pencil")
            Section { Button("Back to the suggestion") { draft = nil }.disabled(saving).accessibilityIdentifier("backToSuggestion") }
        }
        if reviewing, let suggestion { review(email, suggestion) }
        else if email.blocked == nil { fields(email) }
        whole(email)
    }

    private func notice(_ text: String, _ symbol: String) -> some View {
        Section {
            Label { Text(verbatim: text) } icon: { Image(systemName: symbol).foregroundStyle(.orange) }
                .font(.subheadline)
        }
    }

    @ViewBuilder private func review(_ email: CampaignEmail, _ suggestion: CampaignEmail.Suggestion) -> some View {
        let changes = email.parts.filter { suggestion.parts[$0.name] != $0.value }
        ForEach(changes, id: \.name) { part in
            Section(email.label(part.name)) {
                version("Now", part.value).foregroundStyle(.secondary)
                version("Suggested", suggestion.parts[part.name] ?? "")
                    .accessibilityIdentifier("suggested-\(part.name)")
            }
        }
        Section {
            Button { Task { await save(email) } } label: {
                HStack {
                    Text(saving ? (email.check == nil ? "Saving…" : "Saving and checking…") : "Use this").fontWeight(.semibold)
                    Spacer(minLength: 8)
                    if saving { ProgressView() }
                }
            }
            .accessibilityIdentifier("useSuggestion")
            Button("Change it") { draft = suggestion.parts }.accessibilityIdentifier("changeSuggestion")
            discardButton
        } footer: {
            Text([suggestion.check?.sentence, "This email waits until you decide. Everyone else’s is unaffected."]
                .compactMap { $0 }.joined(separator: " "))
        }
        .disabled(saving)
    }

    private func version(_ title: String, _ text: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.footnote).foregroundStyle(.secondary)
            Text(verbatim: text).textSelection(.enabled)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }

    private var discardButton: some View {
        Button("Discard suggestion", role: .destructive) { Task { await discard() } }
            .disabled(saving)
            .accessibilityIdentifier("discardSuggestion")
    }

    @ViewBuilder private func fields(_ email: CampaignEmail) -> some View {
        ForEach(email.parts, id: \.name) { part in
            Section {
                // One line in a subject still wraps, so a long one can be read whole.
                TextField(email.label(part.name), text: binding(part), axis: .vertical)
                    .accessibilityIdentifier("emailPart-\(part.name)")
            } header: { Text(email.label(part.name)) } footer: {
                if part.name == email.parts.last?.name {
                    Text("Only this person’s email changes." + (email.approved ? " Saving approves the new words for them." : "")
                         + (email.check == nil ? "" : " The email check reads it as soon as you save."))
                }
            }
        }
        .disabled(saving)
        // The check read the saved words, not the ones being typed.
        if let check = email.check, !savedButStopped, !changed {
            Section("Email check") { Text(verbatim: check.sentence).font(.subheadline) }
        }
    }

    private func binding(_ part: CampaignEmail.Part) -> Binding<String> {
        Binding(get: { text[part.name] ?? "" }, set: { value in
            // Return in a subject means done, never a second line.
            var next = text
            next[part.name] = part.singleLine ? value.replacing(#/\s*\n\s*/#, with: " ") : value
            guard next != text else { return }
            draft = next
            savedButStopped = false
        })
    }

    @ViewBuilder private func whole(_ email: CampaignEmail) -> some View {
        let steps = email.rendered(text)
        ForEach(steps) { step in
            Section {
                VStack(alignment: .leading, spacing: 8) {
                    Text(verbatim: step.subject).font(.subheadline.weight(.semibold))
                    Text(verbatim: step.body).font(.subheadline)
                        .accessibilityIdentifier("wholeEmail-\(step.id)")
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .textSelection(.enabled)
                .padding(.vertical, 4)
            } header: { Text("How it reads: \(step.title.lowercased())") } footer: {
                if step.id == steps.last?.id { Text("Your address and the unsubscribe line are added when it sends.") }
            }
        }
    }

    private func load() async {
        error = nil
        do {
            let latest = try await store.openEmail(item)
            // What they typed stays when the email is the one they typed it for.
            if latest.revision != email?.revision { draft = nil }
            email = latest
            savedButStopped = false
        } catch {
            if !(error is CancellationError) { self.error = store.friendly(error) }
        }
    }

    private func save(_ shown: CampaignEmail) async {
        await commit {
            let saved = try await store.saveEmail(shown, parts: text)
            // Stay for what still needs a person; otherwise the job is done.
            guard saved.check?.stops == true else { return nil }
            return saved
        }
    }

    private func discard() async {
        guard let email else { return }
        await commit {
            try await store.discardEdit(email)
            return nil
        }
    }

    /// `run` returns the email to keep showing, or nil when the sheet can close.
    private func commit(_ run: () async throws -> CampaignEmail?) async {
        guard !saving else { return }
        saving = true; error = nil
        defer { saving = false }
        do {
            let next = try await run()
            savedTick += 1
            guard let next else { return dismiss() }
            email = next; draft = nil; savedButStopped = true
        } catch MailError.campaignChanged {
            error = "This email changed after you opened it, so nothing was saved."
        } catch {
            self.error = store.friendly(error)
        }
    }
}
