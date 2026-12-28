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
    var createdAt: String?
    /// Why, in the agent's words.
    var reason: String?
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
        var createdAt: String?
        var reason: String?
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
    /// The signature, the "no thanks" line and the address, as they will be sent.
    /// Nil from a mini that doesn't say yet.
    var ending: String?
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
    /// "The subject and opening": what a suggestion changes, when it doesn't say why.
    func changes(in suggestion: Suggestion) -> String {
        let names = parts.filter { suggestion.parts[$0.name] != $0.value }.map { label($0.name).lowercased() }
        return names.isEmpty ? "Nothing in the text." : "The " + names.formatted(.list(type: .and)) + "."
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
    /// Begin with the suggested wording in the fields.
    var fromSuggestion = false
    var id: Self { self }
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

    private var text: [String: String] { draft ?? email?.values ?? [:] }
    private var changed: Bool { draft.map { email?.differs($0) == true } ?? false }
    /// Something of theirs would be lost. The suggested words they started from are still there.
    private var typed: Bool { changed && !(item.fromSuggestion && draft == email?.suggestion?.parts) }
    private var name: String { store.details[item.campaignID]?.name(of: item.recipientID) ?? email?.email ?? "this person" }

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
            .navigationTitle("Your version")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(changed ? "Cancel" : "Close") { if typed { confirmDiscard = true } else { dismiss() } }
                        .disabled(saving)
                        .accessibilityIdentifier("closeCampaignEmail")
                        .confirmationDialog("Discard your changes?", isPresented: $confirmDiscard, titleVisibility: .visible) {
                            Button("Discard changes", role: .destructive) { dismiss() }
                                .accessibilityIdentifier("discardTypedChanges")
                            Button("Keep editing", role: .cancel) { }
                        }
                }
                if let email, email.blocked == nil {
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
            .interactiveDismissDisabled(saving || typed)
            .scrollDismissesKeyboard(.interactively)
        }
        .mailAppearance()
        .task { if email == nil { await load() } }
        .sensoryFeedback(.success, trigger: savedTick)
    }

    @ViewBuilder private func content(_ email: CampaignEmail) -> some View {
        Section {} footer: { Text(verbatim: "Only \(name)’s email changes.").font(.subheadline) }
        if let blocked = email.blocked { notice(blocked, "lock") }
        if savedButStopped, let check = email.check {
            notice("Saved. " + check.sentence, "exclamationmark.shield").accessibilityIdentifier("savedButStopped")
        }
        if email.suggestion != nil, !item.fromSuggestion, email.blocked == nil {
            notice("Saving your version replaces the new wording that was suggested.", "pencil")
        }
        if email.blocked == nil { fields(email) }
        whole(email)
    }

    private func notice(_ text: String, _ symbol: String) -> some View {
        Section {
            Label { Text(verbatim: text) } icon: { Image(systemName: symbol).foregroundStyle(Color.mailCaution) }
                .font(.subheadline)
        }
    }

    @ViewBuilder private func fields(_ email: CampaignEmail) -> some View {
        ForEach(email.parts, id: \.name) { part in
            Section {
                // One line in a subject still wraps, so a long one can be read whole.
                TextField(email.label(part.name), text: binding(part), axis: .vertical)
                    .accessibilityIdentifier("emailPart-\(part.name)")
            } header: { Text(email.label(part.name)) } footer: {
                if part.name == email.parts.last?.name {
                    Text((email.approved ? "Saving approves these words for \(name). " : "")
                         + (email.check == nil ? "" : "It gets checked when you save. If it doesn’t pass, you’ll see why and it stays on hold."))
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
                    if let ending = email.ending { Text(verbatim: ending).font(.footnote).foregroundStyle(.secondary) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .textSelection(.enabled)
                .padding(.vertical, 4)
            } header: { Text("How it reads: \(step.title.lowercased())") } footer: {
                if email.ending == nil, step.id == steps.last?.id { Text("Your address and the unsubscribe line are added when it sends.") }
            }
        }
    }

    private func load() async {
        error = nil
        do {
            let latest = try await store.openEmail(item)
            // What they typed stays when the email is the one they typed it for.
            if latest.revision != email?.revision {
                draft = item.fromSuggestion && latest.suggestion?.stale == false ? latest.suggestion?.parts : nil
            }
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
