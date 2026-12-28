import SwiftUI

/// The Campaigns sheet. Closed phone: a push stack. A window wide enough for
/// two mail columns: list | detail. Both read one path in CampaignsStore.
struct CampaignsSheet: View {
    @Bindable var store: CampaignsStore

    var body: some View {
        GeometryReader { geometry in
            if DuoLayout.resolve(width: geometry.size.width, height: geometry.size.height, fold: nil).split {
                NavigationSplitView {
                    CampaignListView(store: store, selection: Binding(
                        get: { store.path.first },
                        set: { store.path = $0.map { [$0] } ?? [] }))
                        .navigationSplitViewColumnWidth(min: 300, ideal: 340, max: 380)
                } detail: {
                    NavigationStack(path: Binding(
                        get: { Array(store.path.dropFirst()) },
                        set: { store.path = Array(store.path.prefix(1)) + $0 })) {
                        Group {
                            if let first = store.path.first { CampaignDestination(store: store, route: first) }
                            else {
                                ContentUnavailableView("Choose a campaign", systemImage: "megaphone",
                                    description: Text("Its progress, steps and approval appear here."))
                                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                                    .background(Color.mailCanvas)
                            }
                        }
                        .navigationDestination(for: CampaignRoute.self) { CampaignDestination(store: store, route: $0) }
                    }
                }
                .navigationSplitViewStyle(.balanced)
            } else {
                NavigationStack(path: $store.path) {
                    CampaignListView(store: store, selection: nil)
                        .navigationDestination(for: CampaignRoute.self) { CampaignDestination(store: store, route: $0) }
                }
            }
        }
        .tint(Color.accentColor)
        .mailAppearance()
        .interactiveDismissDisabled(store.mutating)
        .sheet(item: $store.editing) { CampaignEmailSheet(store: store, item: $0) }
        .task { await store.load() }
    }
}

struct CampaignDestination: View {
    let store: CampaignsStore
    let route: CampaignRoute
    var body: some View {
        switch route {
        case .settings: CampaignSettingsView(store: store)
        case .campaign(let id): CampaignDetailView(store: store, id: id).id(route)
        case .email(let id, let recipient): CampaignReaderView(store: store, id: id, recipient: recipient).id(route)
        case .people(let id): CampaignPeopleView(store: store, id: id)
        case .details(let id): CampaignMoreView(store: store, id: id)
        case .template(let id): CampaignTemplateView(store: store, id: id)
        case .activity(let id): CampaignActivityView(store: store, id: id)
        case .skipped(let id): CampaignSkippedView(store: store, id: id)
        case .plan(let id): CampaignPlanView(store: store, id: id, openStandard: { store.path = $0 }).id(route)
        case .step(let id, let order): CampaignStepView(store: store, id: id, stepOrder: order)
        }
    }
}

// MARK: - List

struct CampaignListView: View {
    @Bindable var store: CampaignsStore
    var selection: Binding<CampaignRoute?>?
    @AppStorage(FoldedCampaignSections.storageKey) private var folded = FoldedCampaignSections()
    @Environment(\.dismiss) private var dismiss
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        Group {
            if let selection { List(selection: selection) { rows } }
            else { List { rows } }
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .background(Color.mailCanvas)
        .navigationTitle("Campaigns")
        .navigationBarTitleDisplayMode(.large)
        .toolbar {
            ToolbarItem(placement: .confirmationAction) {
                Button("Done") { dismiss() }.accessibilityIdentifier("closeCampaigns")
            }
        }
        .refreshable { await store.load() }
    }

    /// The native sidebar selection: a solid accent row whose content follows
    /// `backgroundProminence`, so text and status colors stay legible.
    private func background(_ route: CampaignRoute) -> Color {
        selection?.wrappedValue == route ? Color.accentColor : Color.mailSurface
    }

    @ViewBuilder private var rows: some View {
        Section {
            NavigationLink(value: CampaignRoute.settings) { setupRow }
                .accessibilityIdentifier("campaignSettings")
                .listRowBackground(background(.settings))
        }
        if let error = store.listState.error {
            Section {
                VStack(alignment: .leading, spacing: 8) {
                    Label("Couldn’t load campaigns", systemImage: "wifi.exclamationmark").font(.headline)
                    Text(error).font(.subheadline).foregroundStyle(.secondary)
                    Button("Try again") { Task { await store.load() } }.accessibilityIdentifier("retryCampaigns")
                }
                .padding(.vertical, 4)
                .listRowBackground(Color.mailSurface)
            }
        }
        if store.campaigns.isEmpty {
            if store.listState == .loading || store.listState == .idle {
                Section {
                    ForEach(0..<3, id: \.self) { _ in
                        CampaignRow(campaign: Self.placeholder).redacted(reason: .placeholder).accessibilityHidden(true)
                            .listRowBackground(Color.mailSurface)
                    }
                }
            } else if store.listState == .loaded {
                ContentUnavailableView("No campaigns", systemImage: "megaphone",
                    description: Text("Ask Chat to draft one. You approve it here before anything is sent."))
                    .listRowBackground(Color.clear)
            }
        }
        ForEach(store.sections, id: \.0) { section, campaigns in
            let open = !folded.contains(section)
            Section {
                if open {
                    ForEach(campaigns) { campaign in
                        NavigationLink(value: CampaignRoute.campaign(campaign.id)) { CampaignRow(campaign: campaign) }
                            .accessibilityIdentifier("campaign-\(campaign.id)")
                            .listRowBackground(background(.campaign(campaign.id)))
                    }
                }
            } header: {
                CampaignSectionHeader(section: section, count: campaigns.count, open: open) {
                    withAnimation(reduceMotion ? nil : .snappy) { folded.toggle(section) }
                }
            }
            // The 44pt header already spaces the sections; closed ones sit together as a short list.
            .listSectionSpacing(open ? 8 : 0)
        }
    }

    private var setupRow: some View {
        let settings = store.settings
        let incomplete = settings.map { !$0.complete } ?? false
        return Label {
            VStack(alignment: .leading, spacing: 2) {
                Text("Campaign settings")
                Text(settings?.statusLine ?? (store.settingsState.error == nil ? "Checking setup…" : "Sending accounts and postal address"))
                    .font(.footnote).foregroundStyle(.secondary)
            }
        } icon: {
            CampaignSetupIcon(incomplete: incomplete)
        }
    }

    static let placeholder = CampaignSummary(id: "placeholder", name: "A campaign name", senderEmail: "sender@example.com", status: "sending")
}

/// The sections somebody closed, remembered between visits. Sections start open.
struct FoldedCampaignSections: RawRepresentable, Equatable {
    static let storageKey = "foldedCampaignSections"
    private var sections: Set<CampaignSection> = []

    init() {}
    init?(rawValue: String) {
        sections = Set(rawValue.split(separator: ",").compactMap { name in
            CampaignSection.allCases.first { "\($0)" == name }
        })
    }
    var rawValue: String { sections.map { "\($0)" }.sorted().joined(separator: ",") }

    func contains(_ section: CampaignSection) -> Bool { sections.contains(section) }
    mutating func toggle(_ section: CampaignSection) {
        if sections.remove(section) == nil { sections.insert(section) }
    }
}

/// The whole header is the button. The count stays put, so a closed section still says what's in it.
private struct CampaignSectionHeader: View {
    let section: CampaignSection
    let count: Int
    let open: Bool
    let toggle: () -> Void

    var body: some View {
        Button(action: toggle) {
            HStack(spacing: 8) {
                Text(section.title)
                Text(count, format: .number).fontWeight(.regular).monospacedDigit()
                Spacer(minLength: 8)
                Image(systemName: "chevron.right").imageScale(.small)
                    .rotationEffect(.degrees(open ? 90 : 0))
            }
            .frame(minHeight: 44)
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(section.title), \(count) \(count == 1 ? "campaign" : "campaigns")")
        .accessibilityValue(open ? "Expanded" : "Collapsed")
        .accessibilityAddTraits(.isHeader)
        .accessibilityIdentifier("campaignSection-\(section)")
    }
}

private struct CampaignSetupIcon: View {
    let incomplete: Bool
    @Environment(\.backgroundProminence) private var prominence
    var body: some View {
        Image(systemName: incomplete ? "exclamationmark.triangle.fill" : "gearshape")
            .foregroundStyle(prominence == .increased ? AnyShapeStyle(.primary)
                             : incomplete ? AnyShapeStyle(Color.orange) : AnyShapeStyle(.secondary))
    }
}

struct CampaignRow: View {
    let campaign: CampaignSummary
    @Environment(\.backgroundProminence) private var prominence
    var body: some View {
        let badge = campaign.badge
        VStack(alignment: .leading, spacing: 4) {
            Text(campaign.name).font(.headline).lineLimit(2)
            if let sender = campaign.senderEmail {
                Text(sender).font(.subheadline).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
            }
            // An unapproved draft's badge says "Needs approval"; its planned day would
            // otherwise only show inside the detail. Approved ones read "Scheduled · day".
            if !campaign.isScheduled, campaign.canChangeStartDate, let day = campaign.firstSendDay {
                HStack(spacing: 4) {
                    Image(systemName: "calendar.badge.clock").imageScale(.small)
                    Text("Starts \(day.formatted(.dateTime.month(.abbreviated).day()))")
                }
                .font(.footnote).foregroundStyle(.secondary)
            }
            if campaign.suggestedEdits > 0 {
                HStack(spacing: 4) {
                    Image(systemName: "pencil").imageScale(.small)
                    Text(campaign.suggestedEdits == 1 ? "1 suggested edit waiting" : "\(campaign.suggestedEdits) suggested edits waiting")
                }
                .font(.footnote).foregroundStyle(.secondary)
            }
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    status(badge)
                    Spacer(minLength: 8)
                    stats
                }
                VStack(alignment: .leading, spacing: 2) { status(badge); stats }
            }
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .combine)
    }
    /// An HStack, not a Label: inside a List row a Label adopts the row's icon column.
    private func status(_ badge: CampaignStatusBadge) -> some View {
        HStack(spacing: 4) {
            Image(systemName: badge.symbol).imageScale(.small)
            Text(badge.title)
        }
        .font(.footnote.weight(.medium))
        .foregroundStyle(prominence == .increased ? AnyShapeStyle(.primary) : AnyShapeStyle(badge.tint))
    }
    private var stats: some View {
        Text("\(campaign.tally.sendsSent) sent · \(campaign.tally.eligible) eligible")
            .font(.footnote).foregroundStyle(.secondary).monospacedDigit()
    }
}

// MARK: - Email check

/// The check's result, with each held email and why, on the screen for prepared
/// wording, so nobody approves without seeing what won't send.
struct CampaignEmailCheckSection: View {
    let store: CampaignsStore
    let campaignID: String
    let check: CampaignEmailCheck?
    /// Redraws a screen that loads its own preview.
    var reload: () async -> Void = {}
    private let shown = 5

    var body: some View {
        if let check, !check.isEmpty {
            Section {
                Label {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(check.counts).monospacedDigit().accessibilityIdentifier("emailCheckCounts")
                        if check.stopped > 0 {
                            Text(check.explanation).font(.footnote).foregroundStyle(.secondary)
                        }
                    }
                } icon: {
                    Image(systemName: check.stopped > 0 ? "exclamationmark.shield" : "checkmark.shield")
                        .foregroundStyle(check.stopped > 0 ? Color.orange : .green)
                }
                rows(check.emails.prefix(shown))
                if check.emails.count > shown {
                    DisclosureGroup("Show \(check.emails.count - shown) more") { rows(check.emails.dropFirst(shown)) }
                }
            } header: { Text("Email check") }
        }
    }

    private func rows(_ emails: ArraySlice<CampaignEmailCheck.Email>) -> some View {
        ForEach(emails) { CheckedEmailRow(store: store, campaignID: campaignID, email: $0, reload: reload) }
    }
}

private struct CheckedEmailRow: View {
    let store: CampaignsStore
    let campaignID: String
    let email: CampaignEmailCheck.Email
    let reload: () async -> Void
    @State private var confirming = false
    @State private var error: String?
    @State private var released = 0

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(verbatim: email.subject.isEmpty ? "No subject" : email.subject).font(.subheadline.weight(.semibold))
            Text(verbatim: email.email).font(.footnote).foregroundStyle(.secondary).textSelection(.enabled)
            Text(verbatim: email.why).font(.footnote).foregroundStyle(.secondary)
                .accessibilityIdentifier("checkedEmailReason-\(email.id)")
            if let error {
                Text(error).font(.footnote).foregroundStyle(.red)
            }
            HStack(spacing: 24) {
                if email.canAllow {
                    Button { confirming = true } label: {
                        Text("Send anyway").frame(minHeight: 44).contentShape(.rect)
                    }
                        .buttonStyle(.borderless)
                        .disabled(store.mutating)
                        .accessibilityLabel("Send anyway to \(email.email)")
                        .accessibilityIdentifier("sendAnyway-\(email.id)")
                        .confirmationDialog("Send this email anyway?", isPresented: $confirming, titleVisibility: .visible) {
                            Button("Send anyway") { Task { await release() } }
                                .accessibilityIdentifier("confirmSendAnyway")
                            Button("Keep holding", role: .cancel) { }
                        } message: {
                            Text("\(email.why). It goes to \(email.email) with the rest of this campaign.")
                        }
                }
            }
        }
        .padding(.vertical, 2)
        .sensoryFeedback(.success, trigger: released)
    }

    private func release() async {
        do {
            try await store.sendAnyway(campaignID, email)
            error = nil
            released += 1
        } catch {
            self.error = store.friendly(error)
        }
        await reload()
    }
}

// MARK: - Settings

struct CampaignSettingsView: View {
    @Bindable var store: CampaignsStore
    @State private var address = ""
    @State private var seeded = false
    @State private var saving = false
    @State private var addressError: String?
    @State private var senderError: String?
    @State private var notice: String?
    @State private var savedTick = 0
    @State private var toggleTick = 0

    private var saved: String { store.settings?.postalAddress ?? "" }
    private var changed: Bool { address.trimmingCharacters(in: .whitespacesAndNewlines) != saved.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        MailForm {
            if let settings = store.settings {
                Section {
                    let accounts = settings.accounts ?? []
                    if accounts.isEmpty { Text("No accounts on the mini").foregroundStyle(.secondary) }
                    ForEach(accounts) { account in
                        Toggle(isOn: Binding(get: { account.campaignSender }, set: { on in Task { await flip(account, on) } })) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(account.email).lineLimit(1).truncationMode(.middle)
                                if let name = account.displayName, !name.isEmpty {
                                    Text(name).font(.footnote).foregroundStyle(.secondary)
                                }
                            }
                        }
                        .disabled(store.pendingSenders.contains(account.id))
                        .accessibilityIdentifier("campaignSender-\(account.id)")
                    }
                } header: { Text("Sending accounts") } footer: {
                    VStack(alignment: .leading, spacing: 6) {
                        if let senderError {
                            Label(senderError, systemImage: "exclamationmark.circle").foregroundStyle(.red)
                                .accessibilityIdentifier("campaignSenderError")
                        }
                        if let notice { Text(notice).foregroundStyle(.orange).accessibilityIdentifier("campaignSenderNotice") }
                        Text("Only accounts switched on here can send campaigns. Each campaign still needs your approval.")
                    }
                }
                Section {
                    TextField("Street, city, state and ZIP", text: $address, axis: .vertical)
                        .lineLimit(3...6)
                        .textContentType(.fullStreetAddress)
                        .disabled(saving)
                        .accessibilityIdentifier("postalAddress")
                } header: { Text("Postal address") } footer: {
                    VStack(alignment: .leading, spacing: 6) {
                        if let addressError {
                            Label(addressError, systemImage: "exclamationmark.circle").foregroundStyle(.red)
                        }
                        Text("Printed at the bottom of every campaign email. Required before you can approve one.")
                    }
                }
            } else if let error = store.settingsState.error {
                ContentUnavailableView {
                    Label("Couldn’t load settings", systemImage: "wifi.exclamationmark")
                } description: { Text(error) } actions: {
                    Button("Try again") { Task { await store.loadSettings() } }
                }
                .listRowBackground(Color.clear)
            } else {
                Section("Sending accounts") {
                    ForEach(0..<2, id: \.self) { _ in Toggle("account@example.com", isOn: .constant(false)).redacted(reason: .placeholder) }
                }.accessibilityHidden(true)
            }
        }
        .navigationTitle("Campaign settings")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .confirmationAction) {
                Button { Task { await save() } } label: {
                    if saving { ProgressView() } else { Text("Save").fontWeight(.semibold) }
                }
                .disabled(!changed || saving || store.settings == nil)
                .accessibilityIdentifier("savePostalAddress")
            }
        }
        .task {
            await store.loadSettings()
            if !seeded, store.settings != nil { address = saved; seeded = true }
        }
        .onChange(of: store.settings?.postalAddress) { _, _ in
            if !seeded, store.settings != nil { address = saved; seeded = true }
        }
        .sensoryFeedback(.success, trigger: savedTick)
        .sensoryFeedback(.selection, trigger: toggleTick)
    }

    private func flip(_ account: CampaignSenderAccount, _ on: Bool) async {
        senderError = nil; notice = nil; toggleTick += 1
        do {
            let change = try await store.setSender(account, enabled: on)
            if !on, let paused = change.pausedCampaigns, paused > 0 {
                notice = "\(account.email) is off. \(paused) active campaign\(paused == 1 ? " was" : "s were") paused."
            }
        } catch is CancellationError {
        } catch {
            senderError = "Couldn’t switch \(account.email) \(on ? "on" : "off"). " + store.friendly(error)
        }
    }

    private func save() async {
        guard changed, !saving else { return }
        saving = true; addressError = nil
        defer { saving = false }
        do {
            address = try await store.savePostalAddress(address) ?? ""
            savedTick += 1
        } catch {
            addressError = store.friendly(error)
        }
    }
}

// MARK: - Step

/// One campaign step's whole message, as stored: the detail list only previews it.
struct CampaignStepView: View {
    let store: CampaignsStore
    let id: String
    let stepOrder: Int

    private var step: CampaignStep? { store.details[id]?.steps?.first { $0.stepOrder == stepOrder } }

    var body: some View {
        MailForm {
            if let step {
                Section {
                    LabeledContent("Sends", value: step.timingText)
                }
                Section("Subject") {
                    Text(step.subjectText)
                        .textSelection(.enabled)
                        .accessibilityIdentifier("campaignStepSubject")
                }
                Section {
                    Text(step.bodyTemplate.flatMap { $0.isEmpty ? nil : $0 } ?? "No message")
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .textSelection(.enabled)
                        .padding(.vertical, 4)
                        .accessibilityIdentifier("campaignStepBody")
                } header: {
                    Text("Message")
                } footer: {
                    Text("Text in double braces is filled in for each person. Open a person on the campaign to read their finished email.")
                }
            } else {
                ContentUnavailableView("Step not available", systemImage: "doc.text",
                                       description: Text("Go back and refresh the campaign."))
            }
        }
        .navigationTitle("Step \(stepOrder)")
        .navigationBarTitleDisplayMode(.inline)
    }
}

// MARK: - Start date

/// Pick, move or clear the day a campaign may start sending. A person may
/// bring it earlier or clear it; agents may only push it later (on the mini).
struct CampaignStartDateSheet: View {
    let summary: CampaignSummary
    let save: (Date?) async throws -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var day: Date
    @State private var saving = false
    @State private var error: String?

    init(summary: CampaignSummary, save: @escaping (Date?) async throws -> Void) {
        self.summary = summary
        self.save = save
        let tomorrow = Calendar.current.date(byAdding: .day, value: 1, to: Calendar.current.startOfDay(for: .now)) ?? .now
        _day = State(initialValue: summary.startDay ?? tomorrow)
    }

    private var range: ClosedRange<Date> {
        let today = Calendar.current.startOfDay(for: .now)
        return today...(Calendar.current.date(byAdding: .day, value: 365, to: today) ?? today)
    }
    private var unchanged: Bool {
        summary.startDay.map { Calendar.current.isDate($0, inSameDayAs: day) } ?? false
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    DatePicker("Start date", selection: $day, in: range, displayedComponents: .date)
                        .datePickerStyle(.graphical)
                        .accessibilityIdentifier("campaignStartDatePicker")
                } footer: {
                    Text("Nothing sends before \(CampaignFormat.startDayText(day)), even once approved. Changing the date never needs re-approval.")
                }
                if summary.startDay != nil {
                    Section {
                        Button("Send as soon as approved", systemImage: "calendar.badge.minus", role: .destructive) {
                            Task { await commit(nil) }
                        }
                        .disabled(saving)
                        .accessibilityIdentifier("clearCampaignStartDate")
                    }
                }
                if let error {
                    Section { Label(error, systemImage: "exclamationmark.circle").foregroundStyle(.red) }
                }
            }
            .navigationTitle("Start date")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(saving) }
                ToolbarItem(placement: .confirmationAction) {
                    if saving { ProgressView() } else {
                        Button("Save") { Task { await commit(day) } }
                            .disabled(unchanged)
                            .accessibilityIdentifier("saveCampaignStartDate")
                    }
                }
            }
            .interactiveDismissDisabled(saving)
        }
        .presentationDetents([.large])
    }

    private func commit(_ value: Date?) async {
        saving = true; error = nil
        do { try await save(value); dismiss() }
        catch { self.error = error.localizedDescription }
        saving = false
    }
}
