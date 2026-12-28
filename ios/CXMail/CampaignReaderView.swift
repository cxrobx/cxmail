import SwiftUI

/// One person's finished email, exactly as it will arrive. When it needs a decision, the
/// new wording and the choices are here too.
struct CampaignReaderView: View {
    let store: CampaignsStore
    let id: String
    let recipient: Int
    @State private var email: CampaignEmail?
    @State private var error: String?
    @State private var saving = false
    /// The old email instead of the new wording.
    @State private var showsOld = false
    @State private var choosing = false
    @State private var doneTick = 0

    private var detail: CampaignDetail? { store.details[id] }
    private var name: String { detail?.name(of: recipient) ?? email?.email ?? "" }
    /// New wording somebody can still use.
    private var suggestion: CampaignEmail.Suggestion? {
        email.flatMap { $0.blocked == nil ? $0.suggestion : nil }.flatMap { $0.stale ? nil : $0 }
    }
    private var needsDecision: Bool {
        guard let email else { return false }
        // Once their first email is out nothing can be edited, but a held follow-up still needs an answer.
        if email.blocked != nil { return detail?.releasable(recipient) != nil }
        return email.suggestion != nil || email.check?.state == "held"
    }

    var body: some View {
        MailForm {
            if let email { content(email) }
            else if error == nil {
                CampaignHeader(title: name.isEmpty ? "Somebody’s name" : name, line: "Opening their email…")
                Section {
                    Text(String(repeating: "The words of an email ", count: 12)).redacted(reason: .placeholder)
                }
                .accessibilityHidden(true)
            }
            if let error {
                Section {
                    Label(error, systemImage: "exclamationmark.circle").foregroundStyle(.red).accessibilityIdentifier("campaignEmailError")
                    Button(email == nil ? "Try again" : "Open the latest version") { Task { await load() } }
                }
            }
        }
        .navigationTitle("").navigationBarTitleDisplayMode(.inline)
        .navigationBarBackButtonHidden(saving)
        .toolbar {
            if let email, email.blocked == nil, !needsDecision {
                ToolbarItem(placement: .topBarTrailing) {
                    // A symbol, so the closed Duo keeps it in the rail and not in a band above the name.
                    Button("Edit", systemImage: "pencil") { edit() }.disabled(store.mutating)
                        .accessibilityLabel("Edit the email to \(name)")
                        .accessibilityIdentifier("editEmail")
                }
            }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) { bar }
        .task { if email == nil { await load() } }
        .onChange(of: store.emailsChanged) { if !saving { Task { await load() } } }
        .refreshable { await load() }
        .sheet(isPresented: $choosing) {
            if let email {
                CampaignChoiceSheet(store: store, email: email, name: name, recipient: recipient) { outcome in
                    choosing = false
                    switch outcome {
                    case .write: edit(fromSuggestion: suggestion != nil)
                    case .leave: leave()
                    case .stay: Task { await load() }
                    case .back: break
                    }
                }
            }
        }
        .sensoryFeedback(.success, trigger: doneTick)
    }

    @ViewBuilder private func content(_ email: CampaignEmail) -> some View {
        CampaignHeader(title: name, line: suggestion == nil ? email.email : "New wording for one email")
        if let blocked = email.blocked {
            if let held = detail?.releasable(recipient) { note("The email check held this. \(held.why).", "exclamationmark.shield") }
            note(blocked, "lock", .secondary)
        }
        else if let suggestion {
            Section {
                VStack(alignment: .leading, spacing: 4) {
                    Text(suggestion.reason == nil ? "What changed" : "Why it changed").fontWeight(.semibold)
                    Text(verbatim: suggestion.reason ?? email.changes(in: suggestion)).font(.subheadline).foregroundStyle(.secondary)
                    if let check = suggestion.check, check.stops {
                        Text(verbatim: check.sentence).font(.subheadline).foregroundStyle(Color.mailCaution).padding(.top, 4)
                    }
                }
                .padding(.vertical, 4)
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("whyItChanged")
            }
        } else if email.suggestion != nil {
            note("New wording was suggested, but this email has changed since, so it can’t be used.", "clock.badge.exclamationmark")
        } else if let check = email.check, check.stops {
            note(check.sentence, "exclamationmark.shield")
        } else if email.check?.state == "allowed", let check = email.check { note(check.sentence, "checkmark.shield", .secondary) }
        words(email)
        if suggestion != nil, !showsOld {
            Section {
                Button("Show the old email") { showsOld = true }
                    .listRowBackground(Color.clear)
                    .accessibilityIdentifier("showOldEmail")
            }
        }
    }

    private func note(_ text: String, _ symbol: String, _ tint: Color = .mailCaution) -> some View {
        Section {
            Label { Text(verbatim: text).font(.subheadline) } icon: { Image(systemName: symbol).foregroundStyle(tint) }
                .accessibilityIdentifier("emailNote")
        }
    }

    @ViewBuilder private func words(_ email: CampaignEmail) -> some View {
        let old = email.rendered(email.values)
        let new = suggestion.map { email.rendered($0.parts) }
        let marks = new != nil && !showsOld
        let shown = marks ? new ?? old : old
        ForEach(Array(shown.enumerated()), id: \.element.id) { index, step in
            Section {
                VStack(alignment: .leading, spacing: 12) {
                    text(step.subject, since: marks ? old[index].subject : nil).font(.headline)
                        .accessibilityIdentifier("emailSubject-\(step.id)")
                    Divider()
                    text(step.body, since: marks ? old[index].body : nil).accessibilityIdentifier("emailBody-\(step.id)")
                    if let ending = email.ending {
                        Text(verbatim: ending).font(.subheadline).foregroundStyle(.secondary).accessibilityIdentifier("emailEnding-\(step.id)")
                    }
                }
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.vertical, 8)
            } header: {
                if index > 0 { Text(followUp(step)) }
                else if new != nil, showsOld { Text("The old email") }
            } footer: {
                if email.ending == nil, index == shown.count - 1 {
                    Text("The “no thanks” line and any address are added when it sends.")
                }
            }
        }
    }
    private func text(_ now: String, since old: String?) -> Text {
        old.map { Text(CampaignWords.highlighted(now, since: $0)) } ?? Text(verbatim: now)
    }
    private func followUp(_ step: CampaignEmail.Rendered) -> String {
        guard let sent = detail?.steps?.first(where: { $0.stepOrder == step.id }), let days = sent.delayDays, days > 0 else { return step.title }
        return "\(step.title), \(days) day\(days == 1 ? "" : "s") later"
    }

    // MARK: The bottom bar

    /// The emails a draft lets you read one after the other.
    private var order: [Int] {
        guard let detail, detail.summary.status == "draft" else { return [] }
        let waiting = Set(detail.needs { _ in false }.map(\.id))
        return detail.rows(except: waiting).filter { !$0.leftOut }.map(\.id)
    }

    @ViewBuilder private var bar: some View {
        if let email, needsDecision {
            CampaignBar {
                if suggestion != nil, showsOld {
                    // Only the words on screen can be accepted.
                    CampaignButton(title: "Show the new email", secondary: true) { showsOld = false }.accessibilityIdentifier("showNewEmail")
                } else if suggestion != nil {
                    HStack(spacing: 10) {
                        CampaignButton(title: "Use this", busy: saving) { Task { await use(email) } }.accessibilityIdentifier("useSuggestion")
                        CampaignButton(title: "Don’t use it", secondary: true) { choosing = true }.disabled(saving)
                            .accessibilityIdentifier("refuseSuggestion")
                    }
                    Text(email.approved ? "Using it approves this email. Nothing sends early." : "Using it sends nothing today.")
                        .font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
                } else {
                    CampaignButton(title: "Choose what to do") { choosing = true }.accessibilityIdentifier("chooseForEmail")
                }
            }
        } else if email != nil, let index = order.firstIndex(of: recipient), order.count > 1 {
            CampaignBar {
                HStack(spacing: 16) {
                    Text("Email \(index + 1) of \(order.count)").font(.subheadline).foregroundStyle(.secondary).monospacedDigit()
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .accessibilityIdentifier("emailPosition")
                    if index + 1 < order.count {
                        // Back goes to the campaign, not through every email read on the way.
                        CampaignButton(title: "Next email") { replace(with: order[index + 1]) }.accessibilityIdentifier("nextEmail")
                    } else {
                        CampaignButton(title: "Done") { leave() }.accessibilityIdentifier("doneReading")
                    }
                }
            }
        }
    }

    private func replace(with next: Int) {
        guard let last = store.path.lastIndex(of: .email(id, recipient)) else { return }
        store.path[last] = .email(id, next)
    }
    private func leave() { if store.path.last == .email(id, recipient) { store.path.removeLast() } }
    private func edit(fromSuggestion: Bool = false) {
        store.editing = .init(campaignID: id, recipientID: recipient, fromSuggestion: fromSuggestion)
    }

    private func load() async {
        error = nil
        do {
            if detail == nil { await store.loadDetail(id) }
            let latest = try await store.openEmail(.init(campaignID: id, recipientID: recipient))
            email = latest
            if latest.suggestion == nil { showsOld = false }
            if let row = detail?.recipients?.first(where: { $0.id == recipient }) { store.memory.markRead(CampaignMemory.key(id, row)) }
        } catch {
            if !(error is CancellationError), (error as? URLError)?.code != .cancelled { self.error = store.friendly(error) }
        }
    }

    private func use(_ shown: CampaignEmail) async {
        guard let parts = suggestion?.parts, !saving else { return }
        saving = true; error = nil
        defer { saving = false }
        do {
            let saved = try await store.saveEmail(shown, parts: parts)
            doneTick += 1
            // Stay for what still needs a person; otherwise the job is done.
            if saved.check?.state == "held" { email = saved } else { leave() }
        } catch MailError.campaignChanged {
            error = "This email changed after you opened it, so nothing was saved."
        } catch { self.error = store.friendly(error) }
    }
}

// MARK: - Long press

extension View {
    /// Hold an email's row to see it without leaving the list.
    func campaignEmailPreview(_ store: CampaignsStore, _ id: String, _ recipient: Int) -> some View {
        contextMenu {
            Button("Open email", systemImage: "envelope.open") { store.path.append(.email(id, recipient)) }
                .accessibilityIdentifier("openPreviewedEmail")
        } preview: { CampaignEmailPreview(store: store, id: id, recipient: recipient) }
    }
}

/// The email as a page: who it's to, then what they will read, as tall as the words need.
/// A long one fades out at the bottom, so looking never marks it as read. It writes nothing
/// to the store, which would redraw the list under it.
struct CampaignEmailPreview: View {
    let store: CampaignsStore
    let id: String
    let recipient: Int
    @State private var email: CampaignEmail?
    @State private var error: String?
    @State private var wordsHeight: CGFloat = 0
    @State private var roomHeight: CGFloat = 0

    private var detail: CampaignDetail? { store.details[id] }
    private var person: CampaignRecipient? { detail?.recipients?.first { $0.id == recipient } }
    private var cut: Bool { wordsHeight > roomHeight + 1 }

    var body: some View {
        FittedHeight(width: 360, most: 540) {
            VStack(alignment: .leading, spacing: 0) {
                to.padding(.horizontal, 20).padding(.top, 20).padding(.bottom, 16)
                FittedHeight {
                    words.padding(.horizontal, 20).padding(.bottom, 24)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { wordsHeight = $0 }
                }
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { roomHeight = $0 }
                .mask {
                    VStack(spacing: 0) {
                        Color.black
                        LinearGradient(colors: [.black, .black.opacity(cut ? 0 : 1)], startPoint: .top, endPoint: .bottom).frame(height: 64)
                    }
                }
                if let email { after(email) }
            }
        }
        .background(Color.mailSurface)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("campaignEmailPreview")
        .task {
            do { email = try await store.openEmail(.init(campaignID: id, recipientID: recipient)) }
            catch {
                if !(error is CancellationError), (error as? URLError)?.code != .cancelled { self.error = store.friendly(error) }
            }
        }
    }

    private var to: some View {
        let address = email?.email ?? person?.email ?? ""
        let name = detail?.name(of: recipient) ?? address
        return HStack(spacing: 12) {
            SenderInitial(name: name, size: 36)
            VStack(alignment: .leading, spacing: 1) {
                Text(verbatim: name).font(.headline)
                // Somebody without a name already goes by their address.
                if name != address { Text(verbatim: "To: " + address).font(.subheadline).foregroundStyle(.secondary) }
            }
            .lineLimit(1).minimumScaleFactor(0.8).truncationMode(.middle)
        }
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder private var words: some View {
        if let email, let first = email.rendered(suggested(email) ?? email.values).first {
            page(first.subject, first.body, email.ending)
        } else if let error {
            Label(error, systemImage: "exclamationmark.circle").font(.subheadline).foregroundStyle(.secondary)
        } else {
            // About as long as the email will be, so the page doesn't jump when it arrives.
            let body = detail?.steps?.min { $0.stepOrder < $1.stepOrder }?.bodyTemplate
            page(person.flatMap { detail?.subject(of: $0) } ?? "The subject of an email",
                 CampaignEmail.fill(body ?? String(repeating: "The words of an email ", count: 12), person?.slots ?? [:]),
                 String(repeating: "How it ends ", count: 8))
                .redacted(reason: .placeholder).accessibilityHidden(true)
        }
    }
    private func page(_ subject: String, _ body: String, _ ending: String?) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(verbatim: subject).font(.title3.weight(.semibold)).padding(.bottom, 12)
                .accessibilityIdentifier("previewSubject")
            Text(verbatim: body).lineSpacing(3).accessibilityIdentifier("previewBody")
            if let ending {
                Text(verbatim: ending).font(.footnote).foregroundStyle(.secondary).padding(.top, 20)
                    .accessibilityIdentifier("previewEnding")
            }
        }
    }

    /// What the words alone don't say, always in view under them.
    @ViewBuilder private func after(_ email: CampaignEmail) -> some View {
        let later = email.steps.count - 1
        let new = suggested(email) != nil
        let held = new || email.blocked != nil ? nil : email.check.flatMap(hold)
        if new || held != nil || later > 0 {
            Divider()
            VStack(alignment: .leading, spacing: 6) {
                if new { Label("New wording, not used yet", systemImage: "pencil.line").foregroundStyle(Color.mailCaution) }
                if let held { Label(held, systemImage: "exclamationmark.shield").foregroundStyle(Color.mailCaution) }
                if later > 0 {
                    Label("\(later) follow-up\(later == 1 ? "" : "s") if no reply", systemImage: "arrow.turn.down.right")
                        .foregroundStyle(.secondary)
                }
            }
            .font(.subheadline)
            .padding(.horizontal, 20).padding(.vertical, 14)
        }
    }

    /// Why it won't go out, in a few words. The reader has the whole sentence.
    private func hold(_ check: CampaignWordsCheck) -> String? {
        guard check.stops else { return nil }
        return check.state == "held" && !check.reasons.isEmpty ? "On hold: " + check.reasons.joined(separator: "; ") : "On hold until it’s checked"
    }
    /// New wording somebody can still use: the reader opens on it too.
    private func suggested(_ email: CampaignEmail) -> [String: String]? {
        guard email.blocked == nil, let suggestion = email.suggestion, !suggestion.stale else { return nil }
        return suggestion.parts
    }
}

/// As tall as its content, up to the room there is. Content that needs more keeps its full
/// height and runs off the bottom. Squeezed instead, an email would lose its middle and
/// still end with its footer, as if that were all of it.
private struct FittedHeight: Layout {
    /// Set on the page itself, which shares out the room. Unset, the content gets its full height.
    var width: CGFloat?
    var most: CGFloat = .infinity

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard let content = subviews.first else { return .zero }
        let wide = width.map { min(proposal.width ?? $0, $0) } ?? proposal.width
        let size = content.sizeThatFits(.init(width: wide, height: nil))
        return CGSize(width: wide ?? size.width, height: min(size.height, most, proposal.height ?? .infinity))
    }
    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        guard let content = subviews.first else { return }
        content.place(at: bounds.origin, proposal: .init(width: bounds.width, height: width == nil ? nil : bounds.height))
    }
}

// MARK: - What should happen with them?

struct CampaignChoiceSheet: View {
    enum Outcome { case write, leave, stay, back }
    let store: CampaignsStore
    let email: CampaignEmail
    let name: String
    let recipient: Int
    let finish: (Outcome) -> Void
    @State private var busy = false
    @State private var error: String?
    @State private var confirmLeaveOut = false
    @State private var confirmSend = false

    private var detail: CampaignDetail? { store.details[email.campaignId] }
    private var suggestion: CampaignEmail.Suggestion? { email.suggestion }
    private var usable: Bool { suggestion?.stale == false }
    /// The words as they stand can't go out.
    private var stopped: Bool { email.check?.stops == true }
    private var checked: CampaignEmailCheck.Email? { detail?.releasable(recipient) }
    /// Their first email is out, so the words and the person stay as they are.
    private var started: Bool { email.blocked != nil }

    var body: some View {
        CampaignQuestion {
            VStack(alignment: .leading, spacing: 6) {
                Text(verbatim: "What should happen with \(name)?").font(.title2.bold()).accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("choiceQuestion")
                Text(verbatim: why).font(.subheadline).foregroundStyle(.secondary)
            }
            VStack(spacing: 0) {
                if !started {
                    choice("Write my own", usable ? "Start from the new wording and change it" : "Change the words yourself", "writeMyOwn") { finish(.write) }
                }
                if suggestion != nil, !stopped, !started {
                    line
                    choice("Keep the old email", email.approved ? "It goes out as you approved it" : "Nothing changes", "keepOldEmail") {
                        run { try await store.discardEdit(email) }
                    }
                }
                if checked != nil {
                    if !started { line }
                    choice("Send it anyway", "It goes out as it is", "sendAnyway") { confirmSend = true }
                }
                // A mini that shows how an email ends can also leave one person out.
                if email.ending != nil, !started {
                    line
                    choice("Leave \(name) out", others, "leaveOut") { confirmLeaveOut = true }
                }
                line
                choice("Decide later", "\(name) stays on hold", "decideLater") {
                    if usable { store.memory.turnDown(email.campaignId, recipient, suggestion?.createdAt) }
                    finish(.leave)
                }
            }
            .campaignCard()
            .disabled(busy || store.mutating)
            if let error {
                Label(error, systemImage: "exclamationmark.circle").font(.subheadline).foregroundStyle(.red)
                    .accessibilityIdentifier("choiceError")
            }
            CampaignButton(title: usable ? "Back to the new email" : "Back to the email", busy: busy, secondary: true) { finish(error == nil ? .back : .stay) }
                .accessibilityIdentifier("backToEmail")
        }
        .interactiveDismissDisabled(busy)
        .confirmationDialog("Leave \(name) out?", isPresented: $confirmLeaveOut, titleVisibility: .visible) {
            Button("Leave out", role: .destructive) { run { try await store.leaveOut(email) } }.accessibilityIdentifier("confirmLeaveOut")
            Button("Cancel", role: .cancel) { }
        } message: { Text("They get nothing from this campaign. You can’t add them back to it.") }
        .confirmationDialog("Send this email anyway?", isPresented: $confirmSend, titleVisibility: .visible) {
            Button("Send anyway") { if let checked { run { try await store.sendAnyway(email.campaignId, checked) } } }
                .accessibilityIdentifier("confirmSendAnyway")
            Button("Keep holding", role: .cancel) { }
        } message: { Text("It goes out as it is, with the rest of this campaign.") }
    }

    private var line: some View { Divider().padding(.leading, 16) }

    private func choice(_ title: String, _ detail: String, _ identifier: String, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: title).fontWeight(.semibold).foregroundStyle(Color.primary)
                    Text(verbatim: detail).font(.subheadline).foregroundStyle(.secondary)
                }
                .multilineTextAlignment(.leading)
                Spacer(minLength: 0)
                Image(systemName: "chevron.right").font(.footnote.weight(.semibold)).foregroundStyle(.tertiary).accessibilityHidden(true)
            }
            .padding(.horizontal, 16).padding(.vertical, 10)
            .frame(maxWidth: .infinity, minHeight: 44)
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(identifier)
    }

    private var why: String {
        if started, let checked { return "The email check held it, so it won’t go out. \(checked.why)." }
        let reasons = (email.check?.reasons ?? []).joined(separator: "; ")
        let because = reasons.isEmpty ? "" : " " + reasons.prefix(1).uppercased() + reasons.dropFirst() + "."
        if suggestion == nil { return "The email check held this one, so it won’t go out." + because }
        if email.check?.state == "held" { return "The old email can’t go out." + because }
        if stopped { return "The old email hasn’t been checked, so it can’t go out yet." }
        return "Nothing goes to them until you choose."
    }
    private var others: String {
        let summary = detail?.summary
        let left = max(0, (summary?.tally.pending ?? 1) - 1)
        guard left > 0 else { return "Nobody else is waiting" }
        let who = left == 1 ? "The other one" : "The other \(left.formatted())"
        guard summary?.isActive == true, let day = summary?.firstSendDay, day > .now else { return "\(who) \(left == 1 ? "isn’t" : "aren’t") affected" }
        return "\(who) still \(left == 1 ? "goes" : "go") out \(day.formatted(.dateTime.weekday(.wide)))"
    }

    private func run(_ action: @escaping () async throws -> Void) {
        guard !busy else { return }
        busy = true; error = nil
        Task {
            defer { busy = false }
            do { try await action(); finish(.leave) }
            catch MailError.campaignChanged { error = "This email changed after you opened it, so nothing was done." }
            catch { self.error = store.friendly(error) }
        }
    }
}
