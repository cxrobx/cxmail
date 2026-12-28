import SwiftUI

/// An identifier is never a server address or a campaign action. Compare the
/// wire spelling too, so URL decoding can't turn an alias into a valid link.
struct CampaignPlanLink: Identifiable {
    let id = UUID()
    let campaignID: String

    static func parse(_ url: URL, host: String? = DraftLink.configuredHost) -> Self? {
        let raw = url.absoluteString
        let id: String
        if let host, !host.isEmpty, host != "links.invalid", raw.hasPrefix("https://\(host)/campaigns/") {
            id = String(raw.dropFirst("https://\(host)/campaigns/".count))
        } else if raw.hasPrefix("cxmail://campaigns/"), raw.hasSuffix("/plan") {
            id = String(raw.dropFirst("cxmail://campaigns/".count).dropLast("/plan".count))
        } else { return nil }
        return validID(id).map { Self(campaignID: $0) }
    }

    static func validID(_ id: String?) -> String? {
        guard let id, id.range(of: #"^cmp_[0-9a-f]{32}\z"#, options: .regularExpression) != nil else { return nil }
        return id
    }
}

struct CampaignPlan: Decodable {
    struct Assignment: Decodable, Identifiable, Equatable {
        let id: Int
        let email, variant, timezone, subject, opener, followup, followupSubject: String
        let district: String?
    }

    let campaignId, name, senderName, senderEmail, windowDays: String
    let windowStartHour, windowEndHour, dailyCap, delayDays: Int
    let delaySecondsOverride: Int?
    let startDate: String?
    let assignments: [Assignment]
    let continuing, completed: Int?
    let staged: Bool
    let reviewSha256: String
    let minGapSeconds, maxGapSeconds, approvalTtlDays: Int?

    var variants: [String] { Set(assignments.map(\.variant)).sorted() }
    var delay: String {
        if let seconds = delaySecondsOverride { return "After \(seconds) seconds" }
        return delayDays == 1 ? "After 1 day" : "After \(delayDays) days"
    }
}

/// A GET either resolves to progress or pairs the editable proposal with its
/// final rendered samples. Neither response authorizes a write.
struct CampaignChange: Decodable {
    let campaignId: String
    let progress: Bool?
    let plan: CampaignPlan?
    let preview: CampaignPreview?

    func valid(for id: String) -> Bool {
        guard campaignId == id, progress != true, let p = plan, let v = preview,
              p.campaignId == id, v.campaignId == id, v.reviewSha256 == p.reviewSha256,
              CampaignFormat.isDigest(p.reviewSha256), v.fingerprints != nil,
              v.senderEmail == p.senderEmail, v.senderDisplayName == p.senderName,
              v.status == "paused", v.needsReapproval == true, v.dailyCap == p.dailyCap,
              v.forecast != nil, p.completed != nil, p.continuing != nil,
              p.startDate == v.startDate, p.windowDays == v.windowDays,
              p.windowStartHour == v.windowStartHour, p.windowEndHour == v.windowEndHour,
              p.minGapSeconds == v.minGapSeconds, p.maxGapSeconds == v.maxGapSeconds,
              p.approvalTtlDays == v.approvalTtlDays,
              !p.assignments.isEmpty, p.variants.count >= 2,
              let samples = v.samples, !samples.isEmpty,
              samples.allSatisfy({ sample in
                  guard let steps = sample.steps, steps.map(\.stepOrder) == [1, 2] else { return false }
                  return steps.allSatisfy { $0.subject?.isEmpty == false && $0.bodyPlain?.isEmpty == false }
              }) else { return false }
        return Set(p.variants).isSubset(of: Set(samples.compactMap { sample in
            p.assignments.first(where: { $0.email == sample.email })?.variant
        }))
    }

    func changes(since old: CampaignChange) -> String? {
        guard let p = plan, let before = old.plan, p.reviewSha256 != before.reviewSha256 else { return nil }
        var fields: [String] = []
        if p.senderName != before.senderName || p.senderEmail != before.senderEmail { fields.append("sender") }
        if p.assignments.map(\.email) != before.assignments.map(\.email) { fields.append("recipients") }
        let prior = Dictionary(before.assignments.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        if p.assignments.contains(where: { row in prior[row.id].map { $0 != row } ?? false }) {
            fields.append("messages or assignments")
        }
        if p.startDate != before.startDate || p.dailyCap != before.dailyCap || p.delay != before.delay ||
            p.windowDays != before.windowDays || p.windowStartHour != before.windowStartHour ||
            p.windowEndHour != before.windowEndHour || p.minGapSeconds != before.minGapSeconds ||
            p.maxGapSeconds != before.maxGapSeconds || p.approvalTtlDays != before.approvalTtlDays {
            fields.append("timing")
        }
        if preview?.postalAddress != old.preview?.postalAddress || preview?.showsAddress != old.preview?.showsAddress { fields.append("postal footer") }
        if fields.isEmpty { fields.append("campaign version") }
        return "Updated " + fields.formatted(.list(type: .and)) + ". Review these changes before approving."
    }

    var confirmation: String {
        guard let p = plan, let v = preview, let forecast = v.forecast else { return "" }
        var lines = ["\(p.assignments.count) will receive the new copy."]
        if let n = p.continuing, n > 0 { lines.append("\(n) will finish the original sequence.") }
        if let n = p.completed, n > 0 { lines.append("\(n) already finished.") }
        if let n = v.excludedTotal, n > 0 { lines.append("\(n) excluded.") }
        lines.append("\nFrom \(p.senderEmail)")
        if let next = CampaignFormat.date(forecast.next) {
            lines.append("Next estimated send \(next.formatted(date: .abbreviated, time: .shortened))")
        } else { lines.append(v.windowText) }
        lines.append("Up to \(forecast.remaining) emails · \(p.dailyCap) per day")
        if forecast.remaining > forecast.beforeExpiry {
            lines.append("\(forecast.remaining - forecast.beforeExpiry) may need renewed approval.")
        }
        return lines.joined(separator: "\n")
    }
}

/// Only the authenticated mini knows which screen a campaign link needs.
struct CampaignLinkSheet: View {
    let store: CampaignsStore
    let id: String
    @Environment(\.dismiss) private var dismiss
    @State private var standard = false

    var body: some View {
        if standard {
            CampaignsSheet(store: store)
        } else {
            NavigationStack {
                CampaignPlanView(store: store, id: id, openStandard: { path in
                    store.path = path
                    standard = true
                })
                .toolbar {
                    ToolbarItem(placement: .confirmationAction) {
                        Button("Done") { dismiss() }.disabled(store.mutating).accessibilityIdentifier("closePlan")
                    }
                }
            }
        }
    }
}

struct CampaignPlanView: View {
    let store: CampaignsStore
    let id: String
    var openStandard: (([CampaignRoute]) -> Void)? = nil
    @Environment(\.scenePhase) private var phase
    @State private var change: CampaignChange?
    @State private var error: String?
    @State private var notice: String?
    @State private var selection: Int?
    @State private var generation = 0
    @State private var loading = false
    @State private var saving = false
    @State private var confirming: CampaignChange?
    @State private var progress = false
    @State private var approved = false

    var body: some View {
        Group {
            if progress {
                CampaignProgressView(store: store, id: id, justApproved: approved)
            } else if saving {
                ProgressView("Approving changes…")
            } else if let error {
                ContentUnavailableView {
                    Label("Check campaign status", systemImage: "doc.text.magnifyingglass")
                } description: { Text(error) } actions: {
                    Button("Reload status and copy") { Task { await load() } }.accessibilityIdentifier("retryPlan")
                }
            } else if let change, let plan = change.plan, let preview = change.preview, let first = plan.assignments.first {
                review(change, plan, preview, plan.assignments.first { $0.id == selection } ?? first)
            } else {
                ProgressView("Checking proposed copy…")
            }
        }
        .navigationTitle(progress ? "Campaign progress" : "Review changes")
        .navigationBarTitleDisplayMode(.inline)
        .navigationBarBackButtonHidden(saving)
        .sensoryFeedback(.success, trigger: approved)
        .task(id: phase) {
            if phase == .active, !saving, !progress { await load() }
            if phase != .active { confirming = nil }
        }
    }

    private func review(_ change: CampaignChange, _ plan: CampaignPlan, _ preview: CampaignPreview, _ current: CampaignPlan.Assignment) -> some View {
        let recipients = plan.assignments.filter { $0.variant == current.variant }
        return List {
            Section {
                VStack(alignment: .leading, spacing: 8) {
                    Text(verbatim: plan.name).font(.headline)
                    if let notice {
                        Label(notice, systemImage: "exclamationmark.triangle").foregroundStyle(.orange)
                    }
                    ForEach(preview.blockers ?? [], id: \.self) { Text($0).foregroundStyle(.red) }
                    Text("From \(plan.senderName) <\(plan.senderEmail)>").textSelection(.enabled)
                }
                .padding(.vertical, 4)
            }
            CampaignEmailCheckSection(store: store, campaignID: id, check: preview.emailCheck) { await load() }
            Section("\(plan.assignments.count) pending recipients") {
                Picker("Variant", selection: Binding(get: { current.variant }, set: { variant in
                    selection = plan.assignments.first { $0.variant == variant }?.id
                })) {
                    ForEach(plan.variants, id: \.self) { variant in
                        Text("\(variant) (\(plan.assignments.filter { $0.variant == variant }.count))").tag(variant)
                    }
                }.accessibilityIdentifier("planVariant")
                NavigationLink {
                    PlanRecipients(rows: recipients, selected: current.id) { selection = $0 }
                } label: {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(verbatim: current.email).foregroundStyle(Color.accentColor)
                        Text(verbatim: [current.timezone, current.district].compactMap { $0 }.joined(separator: " · "))
                            .font(.footnote).foregroundStyle(.secondary)
                    }
                }.accessibilityIdentifier("planRecipient")
            }
            message("Email 1 · Opening message", subject: current.subject, body: current.opener)
            message("Email 2 · \(plan.delay)", subject: current.followupSubject, body: current.followup)
            Section("Final delivery") {
                ForEach(preview.samples ?? [], id: \.email) { sample in
                    DisclosureGroup(sample.label ?? sample.email) {
                        Text(sample.email).font(.subheadline).foregroundStyle(.secondary)
                        ForEach(sample.steps ?? [], id: \.stepOrder) { step in
                            if step.threadedReply == true { Text("Reply in thread").font(.caption) }
                            Text(step.subject ?? "").font(.headline)
                            Text(step.bodyPlain ?? "").textSelection(.enabled)
                        }
                    }
                }
                ForEach(preview.exclusions ?? [], id: \.reason) { group in
                    DisclosureGroup("Excluded · \(CampaignFormat.exclusion(group.reason))") {
                        Text((group.emails ?? []).joined(separator: "\n")).textSelection(.enabled)
                    }
                }
            }
            Section("Sending schedule") {
                if let forecast = preview.forecast { Text(forecast.report).font(.subheadline) }
                if let day = CampaignFormat.startDay(plan.startDate) {
                    Text("Earliest start \(day.formatted(date: .long, time: .omitted))")
                }
                Text(CampaignFormat.window(days: plan.windowDays, start: plan.windowStartHour, end: plan.windowEndHour))
                if let min = plan.minGapSeconds, let max = plan.maxGapSeconds { Text("Gap between sends · \(CampaignFormat.gap(min: min, max: max))") }
                if let days = plan.approvalTtlDays { Text("Approval lasts \(days) days.") }
                Text("Sender and recipient hours must overlap. Up to \(plan.dailyCap) messages a day.")
                if current.district != nil { Text("One message per district in 24 hours.") }
            }.monospacedDigit()
            Section {
                DisclosureGroup("Approval fingerprints") {
                    ForEach([("Messages", preview.stepsSha256), ("Recipients", preview.listSha256),
                             ("Version", plan.reviewSha256)], id: \.0) { item in
                        VStack(alignment: .leading, spacing: 4) {
                            Text(item.0).font(.caption).foregroundStyle(.secondary)
                            Text(item.1 ?? "").font(.caption.monospaced()).textSelection(.enabled)
                        }
                    }
                }
            }
        }
        .safeAreaInset(edge: .bottom) {
            HStack {
                Spacer(minLength: 0)
                Button("Approve changes") { confirming = change }
                    .accessibilityIdentifier("approveChanges")
                    .disabled(preview.blockers?.isEmpty != true)
                    .confirmationDialog("Approve updated campaign?",
                        isPresented: Binding(get: { confirming != nil }, set: { if !$0 { confirming = nil } }),
                        titleVisibility: .visible, presenting: confirming) { shown in
                            Button("Approve & schedule") { Task { await submit(shown) } }
                                .accessibilityIdentifier("confirmChanges")
                            Button("Cancel", role: .cancel) {}
                        } message: { shown in
                            Text(shown.confirmation)
                        }
            }
            .font(.headline)
            .buttonStyle(PlanActionStyle())
            .disabled(loading || saving || store.mutating || phase != .active)
            .padding(.horizontal, 16).padding(.vertical, 8)
        }
        .refreshable { await load() }
    }

    private func message(_ title: String, subject: String, body: String) -> some View {
        Section(title) {
            Text(verbatim: subject).font(.headline).textSelection(.enabled)
            Text(verbatim: body).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
        }
    }

    private func submit(_ shown: CampaignChange) async {
        guard phase == .active, !loading, !saving, !store.mutating, error == nil,
              shown.valid(for: id), shown.preview == change?.preview else { return }
        saving = true
        defer { saving = false }
        do {
            try await store.approveChanges(shown)
            approved = true
            progress = true
        } catch MailError.campaignChanged {
            error = "This version changed. Reload to see what changed before approving."
        } catch {
            self.error = "Approval outcome unknown. Reload the current status before taking any action."
        }
    }

    private func load() async {
        guard !saving, !progress else { return }
        confirming = nil
        loading = true
        generation += 1
        let token = generation
        defer { if token == generation { loading = false } }
        do {
            let result: CampaignChange
            do {
                result = try await store.api.get("/api/campaign-change", query: [.init(name: "id", value: id)])
            } catch MailError.noCampaignPlan {
                // Never switch out of an existing review, including after an uncertain approval.
                guard let openStandard, change == nil, token == generation, !Task.isCancelled else {
                    throw MailError.noCampaignPlan
                }
                let summaries: [CampaignSummary] = try await store.api.get("/api/campaigns")
                let path = try CampaignRoute.standardPath(id: id, in: summaries)
                guard token == generation, !Task.isCancelled, !store.mutating else { return }
                openStandard(path)
                return
            }
            guard token == generation, !Task.isCancelled else { return }
            guard result.campaignId == id else { throw MailError.unexpected }
            if result.progress == true { progress = true; return }
            guard result.valid(for: id) else { throw MailError.unexpected }
            if let change, let message = result.changes(since: change) {
                selection = nil
                notice = message
            }
            change = result
            error = nil
        } catch {
            guard token == generation, !Task.isCancelled else { return }
            self.error = error is URLError ? "Can’t reach the mini. Check your Tailscale connection." : error.localizedDescription
        }
    }
}

private struct CampaignProgressView: View {
    let store: CampaignsStore
    let id: String
    let justApproved: Bool
    @Environment(\.scenePhase) private var phase

    var body: some View {
        List {
            if let error = store.detailStates[id]?.error {
                Section {
                    Text(error)
                    Button("Refresh status") { Task { await store.loadDetail(id) } }
                }
            } else if let detail = store.details[id] {
                let summary = detail.summary
                let counts = summary.tally
                Section {
                    Text(summary.name).font(.headline)
                    Label(summary.badge.title, systemImage: summary.badge.symbol)
                        .foregroundStyle(summary.badge.tint).accessibilityIdentifier("campaignStatus")
                    if let sender = summary.senderEmail { Text(sender).font(.subheadline) }
                } header: { if justApproved && summary.isActive { Text("Campaign approved") } }
                Section("Progress") {
                    LabeledContent("Emails sent", value: String(counts.sendsSent))
                    LabeledContent("Replies", value: String(counts.replied))
                    LabeledContent("Awaiting first email", value: String(counts.pending))
                    if let f = detail.performance?.forecast, f.remaining > 0, summary.isActive {
                        if let next = CampaignFormat.date(f.next) {
                            LabeledContent("Next estimate", value: next.formatted(date: .abbreviated, time: .shortened))
                        }
                        if let expiry = CampaignFormat.date(summary.latestApproval?.expiresAt) {
                            LabeledContent("Approved until", value: expiry.formatted(date: .abbreviated, time: .shortened))
                        }
                        Text(f.report).font(.footnote).foregroundStyle(.secondary)
                    }
                }
                if let performance = detail.performance {
                    Section("Variant performance") {
                        ForEach(performance.variants.keys.sorted(), id: \.self) { label in
                            let metrics = performance.variants[label] ?? [:]
                            let replies = (detail.recipients ?? []).filter {
                                $0.status == "replied" && (performance.assignments?[String($0.id)] ?? "Original") == label
                            }.count
                            VStack(alignment: .leading, spacing: 5) {
                                Text(label).font(.headline)
                                Text("\(metrics["contacted", default: 0]) of \(metrics["assigned", default: 0]) contacted · \(replies) \(replies == 1 ? "reply" : "replies")")
                                    .font(.subheadline).foregroundStyle(.secondary)
                            }.accessibilityIdentifier("variant-\(label)")
                        }
                    }
                }
            } else { ProgressView("Checking progress…") }
        }
        .monospacedDigit()
        .task(id: phase) { if phase == .active { await store.loadDetail(id) } }
        .refreshable { await store.loadDetail(id) }
    }
}

private struct PlanActionStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label.foregroundStyle(Color.accentColor)
            .padding(.horizontal, 16).frame(minHeight: 44)
            .contentShape(Capsule()).padding(4).mailGlass(capsule: true)
            .opacity(configuration.isPressed ? 0.6 : 1)
    }
}

private struct PlanRecipients: View {
    let rows: [CampaignPlan.Assignment]
    let selected: Int
    let select: (Int) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var search = ""
    var body: some View {
        List(rows.filter { search.isEmpty || $0.email.localizedCaseInsensitiveContains(search) }) { row in
            Button {
                select(row.id)
                dismiss()
            } label: {
                HStack {
                    Text(verbatim: row.email).foregroundStyle(.primary)
                    Spacer()
                    if row.id == selected { Image(systemName: "checkmark") }
                }
            }
        }
        .searchable(text: $search, prompt: "Find a recipient")
        .navigationTitle("Recipients")
    }
}
