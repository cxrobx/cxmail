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
        case .review(let id, .approve) where CampaignPlanLink.validID(id) != nil:
            CampaignApprovalView(store: store, id: id).id(route)
        case .review(let id, let mode): CampaignReviewView(store: store, id: id, mode: mode).id(route)
        case .step(let id, let order): CampaignStepView(store: store, id: id, stepOrder: order)
        }
    }
}

// MARK: - List

struct CampaignListView: View {
    @Bindable var store: CampaignsStore
    var selection: Binding<CampaignRoute?>?
    @Environment(\.dismiss) private var dismiss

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
            Section(section.title) {
                ForEach(campaigns) { campaign in
                    NavigationLink(value: CampaignRoute.campaign(campaign.id)) { CampaignRow(campaign: campaign) }
                        .accessibilityIdentifier("campaign-\(campaign.id)")
                        .listRowBackground(background(.campaign(campaign.id)))
                }
            }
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
            if !campaign.isScheduled, campaign.canChangeStartDate, let day = campaign.startDay {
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

// MARK: - Detail

struct CampaignDetailView: View {
    @Bindable var store: CampaignsStore
    let id: String
    @State private var confirmStop = false
    @State private var confirmDelete = false
    @State private var editingStartDate = false
    @State private var busy = false
    @State private var actionError: String?
    @State private var changedTick = 0

    private var detail: CampaignDetail? { store.details[id] }
    private var summary: CampaignSummary? { detail?.summary ?? store.campaigns.first { $0.id == id } }
    private var state: LoadState { store.detailStates[id] ?? .idle }

    var body: some View {
        MailForm {
            if let summary {
                header(summary)
                if let error = actionError {
                    Section {
                        Label(error, systemImage: "exclamationmark.circle").foregroundStyle(.red).accessibilityIdentifier("campaignActionError")
                        Button("Refresh status") { actionError = nil; Task { await store.loadDetail(id) } }
                    }
                }
                if let error = state.error, detail != nil {
                    Section { Label(error, systemImage: "wifi.exclamationmark").foregroundStyle(.secondary) }
                }
                if summary.pauseReason == "experiment_review", summary.reapproval {
                    Section {
                        NavigationLink { CampaignPlanView(store: store, id: id) } label: {
                            Label("Review changes", systemImage: "checkmark.seal")
                        }
                    }
                } else if let mode = summary.reviewMode {
                    Section {
                        NavigationLink(value: CampaignRoute.review(id, mode)) {
                            Label(reviewTitle(summary, mode), systemImage: "checkmark.seal")
                                .fontWeight(.semibold).foregroundStyle(Color.accentColor)
                        }
                        .accessibilityIdentifier("reviewCampaign")
                        .disabled(busy)
                    } footer: {
                        Text("You’ll see rendered samples, every exclusion and the exact fingerprints before anything is sent.")
                    }
                }
                if !summary.isFinished, summary.tally.pending > 0, summary.pauseReason != "experiment_review" {
                    Section {
                        NavigationLink {
                            CampaignPlanView(store: store, id: id)
                        } label: {
                            Label(detail?.performance?.variants.keys.contains(where: { $0 != "Original" }) == true ? "View campaign progress" : "Review proposed copy", systemImage: "doc.text.magnifyingglass")
                        }
                    }
                }
                CampaignSuggestedEditsSection(store: store, campaignID: id, edits: detail?.edits)
                CampaignEmailCheckSection(store: store, campaignID: id, check: detail?.emailCheck, canEdit: true)
                startDate(summary)
                progress(summary)
                limits(summary)
                if let detail {
                    if let performance = detail.performance {
                        Section("Outcomes by recipient") {
                            if performance.forecast.remaining > 0 {
                                Text(performance.forecast.report).font(.subheadline)
                            }
                            ForEach(performance.variants.keys.sorted(), id: \.self) { label in
                                DisclosureGroup(label) {
                                    let metrics = performance.variants[label] ?? [:]
                                    ForEach(metrics.keys.sorted(), id: \.self) { key in
                                        LabeledContent(key.capitalized, value: String(metrics[key] ?? 0))
                                    }
                                }
                            }
                            Text(performance.health ?? "Authentication not checked").font(.footnote)
                        }
                    }
                    steps(detail.steps ?? [])
                    recipients(summary, detail.recipients ?? [])
                    activity(detail.events ?? [])
                } else if let error = state.error {
                    Section {
                        Label(error, systemImage: "wifi.exclamationmark").foregroundStyle(.secondary)
                        Button("Try again") { Task { await store.loadDetail(id) } }
                    }
                } else {
                    Section("Steps") { placeholderRows }
                }
            } else if let error = state.error {
                ContentUnavailableView {
                    Label("Couldn’t load campaign", systemImage: "wifi.exclamationmark")
                } description: { Text(error) } actions: {
                    Button("Try again") { Task { await store.loadDetail(id) } }
                }
                .listRowBackground(Color.clear)
            } else {
                Section { placeholderRows }
                Section { placeholderRows }
            }
        }
        .navigationTitle(summary?.name ?? "Campaign")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            if let summary, !summary.isFinished || summary.canDelete {
                ToolbarItem(placement: .topBarTrailing) {
                    Menu {
                        if summary.isActive {
                            Button("Pause sending", systemImage: "pause") { Task { await pause() } }
                                .accessibilityIdentifier("pauseCampaign")
                        }
                        if !summary.isFinished {
                            Button("Stop campaign…", systemImage: "stop.circle", role: .destructive) { confirmStop = true }
                                .accessibilityIdentifier("stopCampaign")
                        }
                        if summary.canDelete {
                            Section {
                                Button("Delete campaign…", systemImage: "trash", role: .destructive) { confirmDelete = true }
                                    .accessibilityIdentifier("deleteCampaign")
                            }
                        }
                    } label: {
                        if busy { ProgressView() } else { Label("Campaign actions", systemImage: "ellipsis.circle") }
                    }
                    .disabled(busy)
                    .accessibilityIdentifier("campaignActions")
                }
            }
        }
        .task(id: id) { await store.loadDetail(id) }
        .refreshable { await store.loadDetail(id) }
        .confirmationDialog("Stop this campaign?", isPresented: $confirmStop, titleVisibility: .visible) {
            Button("Stop campaign", role: .destructive) { Task { await stop() } }
                .accessibilityIdentifier("confirmStopCampaign")
            Button("Keep campaign", role: .cancel) { }
        } message: {
            Text("Nothing more will be sent from \(summary?.name ?? "this campaign"). Stopping can’t be undone.")
        }
        .confirmationDialog("Delete this campaign?", isPresented: $confirmDelete, titleVisibility: .visible) {
            Button("Delete campaign", role: .destructive) { Task { await delete() } }
                .accessibilityIdentifier("confirmDeleteCampaign")
            Button("Keep campaign", role: .cancel) { }
        } message: {
            Text("It never sent anything, so nothing is lost but the draft.")
        }
        .sensoryFeedback(.impact, trigger: changedTick)
        .sheet(isPresented: $editingStartDate) {
            if let summary {
                CampaignStartDateSheet(summary: summary) { day in
                    try await store.setStartDate(id, day)
                    changedTick += 1
                }
            }
        }
    }

    /// When sending may begin. Editable until the first send; the sheet is a
    /// short, self-contained choice, so it presents over the detail.
    @ViewBuilder private func startDate(_ summary: CampaignSummary) -> some View {
        if summary.canChangeStartDate {
            Section {
                Button { editingStartDate = true } label: {
                    LabeledContent {
                        Text(summary.startDay.map(CampaignFormat.startDayText) ?? "As soon as approved")
                            .foregroundStyle(summary.isScheduled ? Color.accentColor : .secondary)
                    } label: {
                        Label {
                            Text("Start date").foregroundStyle(.primary)
                        } icon: {
                            Image(systemName: "calendar.badge.clock").foregroundStyle(Color.accentColor)
                        }
                    }
                }
                .tint(.primary)
                .disabled(busy || store.mutating)
                .accessibilityIdentifier("campaignStartDate")
            } footer: {
                Text(summary.startDay == nil
                     ? "Pick a day to hold this campaign, for example while its inbox warms up."
                     : "Nothing sends before this day, even once approved. Sending starts when the \(CampaignFormat.hour(summary.windowStartHour ?? 8)) window opens.")
            }
        } else if let day = summary.startDay {
            Section {
                LabeledContent("Started") { Text(CampaignFormat.startDayText(day)) }
            }
        }
    }

    private func reviewTitle(_ summary: CampaignSummary, _ mode: CampaignReviewMode) -> String {
        mode == .resume ? "Review & resume" : summary.reapproval || summary.approvalLapsed ? "Review & re-approve" : "Review & approve"
    }

    @ViewBuilder private func header(_ summary: CampaignSummary) -> some View {
        let badge = summary.badge
        Section {
            Label(badge.title, systemImage: badge.symbol)
                .font(.headline).foregroundStyle(badge.tint)
                .accessibilityIdentifier("campaignStatus")
            if let sender = summary.senderEmail {
                LabeledContent("From") { Text(sender).textSelection(.enabled).lineLimit(1).truncationMode(.middle) }
            }
            if summary.status == "paused", let reason = summary.pauseReason, !summary.reapproval {
                LabeledContent("Reason", value: CampaignFormat.pauseReason(reason))
            }
            if summary.isActive, let next = CampaignFormat.date(summary.nextSendAt) {
                LabeledContent("Next send") { Text(next, format: .relative(presentation: .named)).monospacedDigit() }
            }
        }
        if summary.reapproval {
            Section {
                VStack(alignment: .leading, spacing: 4) {
                    Label("Changed after approval", systemImage: "exclamationmark.triangle.fill")
                        .font(.headline).foregroundStyle(.orange)
                    Text(summary.reapprovalKind == "delta"
                         ? "New recipients were added. Nothing sends until you review and approve them."
                         : "Its steps or recipient list changed. Nothing sends until you review and approve the new version.")
                        .font(.subheadline).foregroundStyle(.secondary)
                }
                .padding(.vertical, 2)
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("reapprovalBanner")
            }
        }
        if summary.tally.sendsUnknown > 0 {
            Section {
                Label("\(summary.tally.sendsUnknown) send\(summary.tally.sendsUnknown == 1 ? "" : "s") ended with an unknown outcome and won’t be retried. Check Sent before acting.",
                      systemImage: "questionmark.circle")
                    .foregroundStyle(.red)
            }
        }
    }

    @ViewBuilder private func progress(_ summary: CampaignSummary) -> some View {
        let t = summary.tally
        Section("Progress") {
            count("Sent", t.sendsSent)
            count("Eligible", t.eligible)
            count("Replied", t.replied)
            count("Bounced", t.bounced)
            count("Unsubscribed", t.unsubscribed)
            count("Excluded", t.excluded)
            if t.sendsFailed > 0 { count("Failed", t.sendsFailed) }
            LabeledContent("Sent today") {
                Text("\(t.sendsTodayCampaign) · \(t.sendsTodayAccount) from account").monospacedDigit()
            }
        }
    }

    private func count(_ title: String, _ value: Int) -> some View {
        LabeledContent(title) { Text(value, format: .number).monospacedDigit() }
    }

    @ViewBuilder private func limits(_ summary: CampaignSummary) -> some View {
        Section("Limits") {
            if let cap = summary.dailyCap {
                LabeledContent("Daily cap") { Text("\(cap) a day").monospacedDigit() }
            }
            LabeledContent("Gap between sends") { Text(summary.gapText).monospacedDigit() }
            LabeledContent("Sending window", value: summary.windowText)
            if let ttl = summary.approvalTtlDays {
                LabeledContent("Approval lasts") { Text("\(ttl) days").monospacedDigit() }
            }
            if let expires = CampaignFormat.date(summary.latestApproval?.expiresAt), !summary.isFinished {
                LabeledContent("Approval expires") { Text(expires, format: .dateTime.month(.abbreviated).day().hour().minute()).monospacedDigit() }
            }
        }
    }

    @ViewBuilder private func steps(_ steps: [CampaignStep]) -> some View {
        Section("Steps") {
            if steps.isEmpty { Text("No steps yet").foregroundStyle(.secondary) }
            ForEach(steps.sorted { $0.stepOrder < $1.stepOrder }, id: \.stableID) { step in
                // The row is a preview; the full message is one push away.
                NavigationLink(value: CampaignRoute.step(id, step.stepOrder)) {
                    VStack(alignment: .leading, spacing: 4) {
                        HStack(alignment: .firstTextBaseline) {
                            Text("Step \(step.stepOrder)").font(.subheadline.weight(.semibold))
                            Spacer()
                            Text(step.timingText)
                                .font(.footnote).foregroundStyle(.secondary).monospacedDigit()
                        }
                        Text(step.subjectText)
                            .font(.subheadline)
                        if let body = step.bodyTemplate, !body.isEmpty {
                            Text(body).font(.footnote).foregroundStyle(.secondary).lineLimit(4)
                        }
                    }
                    .padding(.vertical, 2)
                }
                .accessibilityIdentifier("campaignStep-\(step.stepOrder)")
            }
        }
    }

    @ViewBuilder private func recipients(_ summary: CampaignSummary, _ rows: [CampaignRecipient]) -> some View {
        let t = summary.tally
        let shown = 20
        let canEdit = !summary.isFinished
        Section {
            count("Total", t.totalRecipients)
            count("Waiting", t.pending)
            count("In progress", t.active)
            count("Finished", t.done)
            if !rows.isEmpty {
                DisclosureGroup("Show recipients") {
                    ForEach(rows.prefix(shown)) { recipient($0, canEdit: canEdit) }
                    if rows.count > shown {
                        DisclosureGroup("Show \(rows.count - shown) more") {
                            ForEach(rows.dropFirst(shown)) { recipient($0, canEdit: canEdit) }
                        }
                    }
                }
                .accessibilityIdentifier("showRecipients")
            }
        } header: { Text("Recipients") }
    }

    private func recipient(_ row: CampaignRecipient, canEdit: Bool) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(alignment: .firstTextBaseline) {
                Text(row.email).lineLimit(1).truncationMode(.middle).textSelection(.enabled)
                Spacer(minLength: 8)
                Text(CampaignFormat.recipientStatus(row.status)).font(.footnote).foregroundStyle(.secondary)
                if canEdit, row.status == "pending" {
                    EditCampaignEmailButton(store: store, campaignID: id, recipientID: row.id, email: row.email,
                                            identifier: "editRecipient")
                }
            }
            if let reason = row.excludeReason {
                Text(CampaignFormat.exclusion(reason)).font(.caption).foregroundStyle(.secondary)
            }
        }
    }

    @ViewBuilder private func activity(_ events: [CampaignEvent]) -> some View {
        if !events.isEmpty {
            Section("Recent activity") {
                ForEach(events.prefix(12)) { event in
                    HStack(alignment: .firstTextBaseline) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(CampaignFormat.event(event.eventType)).font(.subheadline)
                            if let actor = event.actor { Text(actor.capitalized).font(.caption).foregroundStyle(.secondary) }
                        }
                        Spacer(minLength: 8)
                        if let date = CampaignFormat.date(event.createdAt) {
                            Text(date, format: .dateTime.month(.abbreviated).day().hour().minute())
                                .font(.footnote).foregroundStyle(.secondary).monospacedDigit()
                        }
                    }
                    .accessibilityElement(children: .combine)
                }
            }
        }
    }

    private var placeholderRows: some View {
        ForEach(0..<3, id: \.self) { _ in
            LabeledContent("Placeholder", value: "000").redacted(reason: .placeholder).accessibilityHidden(true)
        }
    }

    private func pause() async {
        guard !busy else { return }
        busy = true; actionError = nil
        defer { busy = false }
        do { try await store.pause(id); changedTick += 1 }
        catch { actionError = store.friendly(error) + " Refresh before trying again." }
    }

    /// On success the store pops this screen; on failure it stays with the mini's reason.
    private func delete() async {
        guard !busy else { return }
        busy = true; actionError = nil
        defer { busy = false }
        do { try await store.delete(id); changedTick += 1 }
        catch { actionError = store.friendly(error) + " Refresh before trying again." }
    }

    private func stop() async {
        guard !busy else { return }
        busy = true; actionError = nil
        defer { busy = false }
        do { try await store.stop(id); changedTick += 1 }
        catch { actionError = store.friendly(error) + " Refresh before trying again." }
    }
}

// MARK: - Review & approve

/// The check's result, with each held email and why. Shown on the campaign and on
/// both review screens, so nobody approves without seeing what won't send.
struct CampaignEmailCheckSection: View {
    let store: CampaignsStore
    let campaignID: String
    let check: CampaignEmailCheck?
    /// Off where prepared wording is on screen: it is approved first, then edited.
    var canEdit = false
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
        ForEach(emails) { CheckedEmailRow(store: store, campaignID: campaignID, email: $0, canEdit: canEdit, reload: reload) }
    }
}

private struct CheckedEmailRow: View {
    let store: CampaignsStore
    let campaignID: String
    let email: CampaignEmailCheck.Email
    let canEdit: Bool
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
                if canEdit {
                    EditCampaignEmailButton(store: store, campaignID: campaignID, recipientID: email.id, email: email.email)
                }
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

/// Opens the wording that will send. A draft with a prepared plan is reviewed from
/// that plan, which the mini updates first if the draft changed since. Only a
/// campaign without one falls through to its own text.
private struct CampaignApprovalView: View {
    let store: CampaignsStore
    let id: String
    @State private var standard = false

    var body: some View {
        if standard {
            CampaignReviewView(store: store, id: id, mode: .approve)
        } else {
            CampaignPlanView(store: store, id: id, openStandard: { _ in standard = true })
        }
    }
}

struct CampaignReviewView: View {
    @Bindable var store: CampaignsStore
    let id: String
    let mode: CampaignReviewMode
    @State private var preview: CampaignPreview?
    @State private var state: LoadState = .idle
    @State private var confirming: CampaignPreview?
    @State private var saving = false
    /// After an ambiguous failure, the preview must be reloaded before another attempt.
    @State private var attempted = false
    @State private var error: String?
    @State private var changed = false
    @State private var approvedTick = 0

    private var blocked: Bool { !(preview?.blockers ?? []).isEmpty }
    private var canSubmit: Bool {
        preview?.fingerprints != nil && !blocked && !saving && !store.mutating && !attempted && state == .loaded
    }
    private var actionTitle: String { mode == .approve ? "Approve" : "Resume" }

    var body: some View {
        MailForm {
            if changed {
                Section {
                    Label("This campaign changed after you opened it. Review the new version.", systemImage: "arrow.triangle.2.circlepath")
                        .foregroundStyle(.orange)
                        .accessibilityIdentifier("campaignChanged")
                }
            }
            if let error {
                Section {
                    Label(error, systemImage: "exclamationmark.circle").foregroundStyle(.red).accessibilityIdentifier("campaignReviewError")
                    Button("Reload preview") { Task { await load() } }.accessibilityIdentifier("reloadCampaignPreview")
                }
            }
            if let preview { content(preview) }
            else if let failure = state.error {
                ContentUnavailableView {
                    Label("Couldn’t render the preview", systemImage: "wifi.exclamationmark")
                } description: { Text(failure) } actions: {
                    Button("Try again") { Task { await load() } }
                }
                .listRowBackground(Color.clear)
            } else {
                Section {
                    ForEach(0..<4, id: \.self) { _ in LabeledContent("Placeholder", value: "00000").redacted(reason: .placeholder) }
                } footer: { Text("Rendering samples on the mini…") }
                Section {
                    Text(String(repeating: "Rendered sample text ", count: 8)).redacted(reason: .placeholder)
                }.accessibilityHidden(true)
            }
        }
        .navigationTitle(mode == .approve ? "Review & approve" : "Review & resume")
        .navigationBarTitleDisplayMode(.inline)
        .navigationBarBackButtonHidden(saving)
        // The draft review's compact trailing glass capsule, in the safe content
        // area: a scrolled Duo navigation bar drops its trailing items.
        .safeAreaInset(edge: .bottom) {
            HStack {
                Spacer(minLength: 0)
                Button { confirming = preview } label: {
                    HStack(spacing: 6) {
                        if saving { ProgressView() } else { Image(systemName: "checkmark.seal.fill") }
                        Text(saving ? (mode == .approve ? "Approving…" : "Resuming…") : actionTitle)
                    }
                    .font(.headline)
                    .padding(.horizontal, 16)
                    .frame(minHeight: 44)
                    .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .foregroundStyle(canSubmit || saving ? Color.accentColor : Color.secondary)
                .disabled(!canSubmit)
                .accessibilityHint("Shows a final confirmation before anything is sent")
                .accessibilityIdentifier("approveCampaign")
                .padding(4).mailGlass(capsule: true)
            }
            .padding(.horizontal, 16).padding(.vertical, 8)
        }
        .task { if preview == nil { await load() } }
        .onChange(of: store.emailsChanged) { Task { await load() } }
        .refreshable { if !saving { await load() } }
        .confirmationDialog(mode == .approve ? "Approve and start sending?" : "Resume sending?",
                            isPresented: Binding(get: { confirming != nil }, set: { if !$0 { confirming = nil } }),
                            titleVisibility: .visible, presenting: confirming) { shown in
            Button(mode == .approve ? "Approve and start" : "Resume sending") { Task { await submit(shown) } }
                .accessibilityIdentifier("confirmApproveCampaign")
            Button("Cancel", role: .cancel) { }
        } message: { shown in
            Text(confirmation(shown))
        }
        .sensoryFeedback(.success, trigger: approvedTick)
    }

    @ViewBuilder private func content(_ p: CampaignPreview) -> some View {
        if let blockers = p.blockers, !blockers.isEmpty {
            Section {
                ForEach(blockers, id: \.self) { blocker in
                    Label(blocker, systemImage: "xmark.octagon.fill").foregroundStyle(.red)
                        .accessibilityIdentifier("campaignBlocker")
                }
            } header: { Text("Can’t \(mode == .approve ? "approve" : "resume") yet") }
            footer: {
                if blockers.contains(where: { $0.localizedCaseInsensitiveContains("postal") || $0.localizedCaseInsensitiveContains("campaign account") }) {
                    Text("Fix these in Campaign settings.")
                }
            }
        }
        Section {
            if let name = p.campaignName { Text(name).font(.headline) }
            LabeledContent("From") {
                // One Text, so stacked XXXL layout aligns both lines together.
                Text([p.senderDisplayName, p.senderEmail ?? "Unknown sender"].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: "\n"))
                    .textSelection(.enabled)
            }
            LabeledContent("Recipients") {
                Text(recipientsText(p)).monospacedDigit()
            }
            if p.stepTotal > 0 {
                LabeledContent("Up to") { Text("\(emails(p)) emails in \(p.stepTotal) step\(p.stepTotal == 1 ? "" : "s")").monospacedDigit() }
            }
            if let cap = p.dailyCap {
                LabeledContent("Daily cap") { Text("\(cap) a day · \(p.sendsTodayAccount ?? 0) sent today").monospacedDigit() }
            }
            LabeledContent("Gap between sends") { Text(p.gapText).monospacedDigit() }
            LabeledContent("Sending window", value: p.windowText)
            LabeledContent("Starts") {
                Text(CampaignFormat.startDay(p.startDate).map { "\(CampaignFormat.startDayText($0)), \(CampaignFormat.hour(p.windowStartHour ?? 8))" }
                     ?? "As soon as you approve")
            }
            .accessibilityIdentifier("reviewStartDate")
            if let expiry = CampaignFormat.date(p.estimatedExpiry) {
                LabeledContent("Approval expires") {
                    Text(expiry, format: .dateTime.month(.abbreviated).day().hour().minute()).monospacedDigit()
                }
            }
        } footer: {
            if let ttl = p.approvalTtlDays {
                Text(p.startDate == nil
                     ? "Sending pauses after \(ttl) days until you approve again."
                     : "Nothing sends before the start date. Sending pauses \(ttl) days after it until you approve again.")
            }
        }
        CampaignEmailCheckSection(store: store, campaignID: id, check: p.emailCheck, canEdit: true) { await load() }
        if let forecast = p.forecast, forecast.remaining > 0 {
            Section("Sending forecast") { Text(forecast.report).font(.subheadline) }
        }
        if let address = p.postalAddress, !address.isEmpty {
            Section("Postal footer") { Text(address).font(.subheadline).textSelection(.enabled) }
        }
        ForEach(Array((p.samples ?? []).enumerated()), id: \.offset) { index, sample in
            Section {
                LabeledContent("To") { Text(sample.email).lineLimit(1).truncationMode(.middle).textSelection(.enabled) }
                ForEach(sample.steps ?? [], id: \.stepOrder) { step in
                    VStack(alignment: .leading, spacing: 8) {
                        HStack(alignment: .firstTextBaseline) {
                            Text("Step \(step.stepOrder)").font(.footnote.weight(.semibold)).foregroundStyle(.secondary)
                            if step.threadedReply == true { Text("Reply in thread").font(.footnote).foregroundStyle(.secondary) }
                            Spacer()
                            if step.stepOrder > 1, let seconds = p.steps?.first(where: { $0.stepOrder == step.stepOrder })?.delaySecondsOverride {
                                Text("\(seconds) seconds later").font(.footnote).foregroundStyle(.secondary).monospacedDigit()
                            } else if step.stepOrder > 1, let delay = step.delayDays {
                                Text("\(delay) day\(delay == 1 ? "" : "s") later").font(.footnote).foregroundStyle(.secondary).monospacedDigit()
                            }
                        }
                        Text(step.subject ?? "").font(.subheadline.weight(.semibold))
                        Text(step.bodyPlain ?? "").font(.callout)
                    }
                    .textSelection(.enabled)
                    .padding(.vertical, 4)
                    .accessibilityElement(children: .contain)
                    .accessibilityIdentifier("sample-\(index)-step-\(step.stepOrder)")
                }
            } header: {
                Text("Sample \(index + 1) · \(sampleLabel(sample.label))\(sample.isDeltaNew == true ? " · new" : "")")
            }
        }
        if (p.excludedTotal ?? 0) > 0 {
            Section {
                DisclosureGroup {
                    ForEach(p.exclusions ?? [], id: \.reason) { group in
                        VStack(alignment: .leading, spacing: 4) {
                            HStack {
                                Text(CampaignFormat.exclusion(group.reason)).font(.subheadline)
                                Spacer()
                                Text(group.count ?? group.emails?.count ?? 0, format: .number).font(.subheadline).monospacedDigit().foregroundStyle(.secondary)
                            }
                            if let emails = group.emails, !emails.isEmpty {
                                Text(emails.prefix(15).joined(separator: ", ") + (emails.count > 15 ? " and \(emails.count - 15) more" : ""))
                                    .font(.footnote).foregroundStyle(.secondary).textSelection(.enabled)
                            }
                        }
                    }
                } label: {
                    Text("\(p.excludedTotal ?? 0) excluded").monospacedDigit()
                }
                .accessibilityIdentifier("campaignExclusions")
            } footer: { Text("Excluded people get nothing from this campaign.") }
        }
        Section {
            fingerprint("Steps", p.stepsSha256)
            fingerprint("Recipient list", p.listSha256)
            if let version = p.reviewSha256 {
                Text("Campaign version").font(.caption).foregroundStyle(.secondary)
                Text(verbatim: version).font(.caption.monospaced()).textSelection(.enabled)
            }
        } header: { Text("Approval fingerprints") } footer: {
            Text("Your approval covers exactly these. If the steps or list change, the mini refuses it and you review again.")
        }
    }

    private func fingerprint(_ title: String, _ value: String?) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).font(.caption).foregroundStyle(.secondary)
            Text(value ?? "Missing").font(.caption.monospaced()).textSelection(.enabled)
                .accessibilityIdentifier("fingerprint-\(title == "Steps" ? "steps" : "list")")
        }
        .padding(.vertical, 2)
    }

    private func sampleLabel(_ label: String?) -> String {
        guard let label, !label.isEmpty else { return "Recipient" }
        return label.prefix(1).uppercased() + label.dropFirst()
    }
    private func recipientsText(_ p: CampaignPreview) -> String {
        let eligible = p.eligibleCount ?? 0
        if let new = p.deltaNewCount, new > 0, new != eligible { return "\(eligible) eligible · \(new) new" }
        return "\(eligible) eligible"
    }
    private func emails(_ p: CampaignPreview) -> Int { p.forecast?.remaining ?? ((p.eligibleCount ?? 0) * max(1, p.stepTotal)) }

    private func confirmation(_ p: CampaignPreview) -> String {
        let sender = p.senderEmail ?? "the campaign account"
        let cap = p.dailyCap.map { "at most \($0) a day" } ?? "within its daily cap"
        let window = p.windowText.prefix(1).lowercased() + p.windowText.dropFirst()
        if mode == .resume {
            return "Sending resumes from \(sender) to the remaining eligible recipients, \(cap), \(window). Only this exact version is approved."
        }
        return "Up to \(emails(p)) emails to \(p.eligibleCount ?? 0) people from \(sender), \(cap), \(window). Only this exact version is approved."
    }

    private func load() async {
        guard !saving, state != .loading else { return }
        state = .loading
        confirming = nil
        preview = nil
        do {
            let result = try await store.preview(id)
            guard result.campaignId == id else { throw MailError.unexpected }
            if result.reviewSha256 != nil, mode == .approve {
                // Changed, or its approval ran out: either way it is paused for a new approval.
                guard result.status == "paused",
                      let samples = result.samples, !samples.isEmpty,
                      samples.allSatisfy({ $0.steps?.count == 2 }) else {
                    throw MailError.server("Check the current campaign status and rendered messages before approving.")
                }
            }
            preview = result
            state = .loaded; attempted = false; error = nil
        } catch {
            state = .failed(store.friendly(error))
            attempted = true
        }
    }

    private func submit(_ shown: CampaignPreview) async {
        guard canSubmit, shown == preview else { return }
        saving = true; error = nil
        defer { saving = false }
        do {
            try await store.review(shown, mode: mode)
            approvedTick += 1
            attempted = true
            if store.path.last == .review(id, mode) { store.path.removeLast() }
        } catch MailError.campaignChanged {
            // Never resend the stale fingerprints: show the new version instead.
            changed = true
            preview = nil
            saving = false
            await load()
        } catch {
            attempted = true
            self.error = store.friendly(error) + " Check the campaign’s status before trying again."
        }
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
                    Text("Text in double braces is filled in for each recipient. Review shows rendered samples.")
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
