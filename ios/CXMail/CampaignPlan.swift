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
        guard id.range(of: #"^cmp_[0-9a-f]{32}\z"#, options: .regularExpression) != nil else { return nil }
        return Self(campaignID: id)
    }
}

struct CampaignPlan: Decodable {
    struct Assignment: Decodable, Identifiable {
        let id: Int
        let email, variant, timezone, subject, opener, followup, followupSubject: String
        let district: String?
    }

    let campaignId, name, senderName, senderEmail, windowDays: String
    let windowStartHour, windowEndHour, dailyCap, delayDays: Int
    let delaySecondsOverride: Int?
    let startDate: String?
    let assignments: [Assignment]

    var variants: [String] { Set(assignments.map(\.variant)).sorted() }
    var delay: String {
        if let seconds = delaySecondsOverride { return "After \(seconds) seconds" }
        return delayDays == 1 ? "After 1 day" : "After \(delayDays) days"
    }
}

/// Separate from campaign approval and live previews. No local mail cache,
/// no HTML renderer, and no campaign mutation commands on this screen.
struct CampaignPlanView: View {
    let api: APIClient
    let id: String
    @Environment(\.scenePhase) private var phase
    @State private var plan: CampaignPlan?
    @State private var error: String?
    @State private var selection: Int?
    @State private var generation = 0

    var body: some View {
        Group {
            if let plan, let first = plan.assignments.first {
                review(plan, plan.assignments.first { $0.id == selection } ?? first)
            } else if let error {
                ContentUnavailableView {
                    Label("Proposed copy unavailable", systemImage: "doc.text.magnifyingglass")
                } description: { Text(error) } actions: {
                    Button("Try again") { Task { await load() } }.accessibilityIdentifier("retryPlan")
                }
            } else {
                ProgressView("Checking proposed copy…")
            }
        }
        .navigationTitle("Proposed copy")
        .navigationBarTitleDisplayMode(.inline)
        .task(id: phase) { if phase == .active { await load() } }
    }

    private func review(_ plan: CampaignPlan, _ current: CampaignPlan.Assignment) -> some View {
        let recipients = plan.assignments.filter { $0.variant == current.variant }
        return List {
            Section {
                VStack(alignment: .leading, spacing: 8) {
                    Text(verbatim: plan.name).font(.headline)
                    Text("Read only · Separate from live campaign copy").font(.subheadline).foregroundStyle(.secondary)
                    Text("From \(plan.senderName) <\(plan.senderEmail)>").textSelection(.enabled)
                }
                .padding(.vertical, 4)
            }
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
            Section("Proposed timing") {
                if let day = CampaignFormat.startDay(plan.startDate) {
                    Text("Earliest start \(day.formatted(date: .long, time: .omitted))")
                }
                Text(CampaignFormat.window(days: plan.windowDays, start: plan.windowStartHour, end: plan.windowEndHour))
                Text("Sender and recipient hours must overlap. Up to \(plan.dailyCap) messages a day.")
                if current.district != nil { Text("One message per district in 24 hours.") }
            }.monospacedDigit()
        }
        .refreshable { await load() }
    }

    private func message(_ title: String, subject: String, body: String) -> some View {
        Section(title) {
            Text(verbatim: subject).font(.headline).textSelection(.enabled)
            Text(verbatim: body).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
        }
    }

    private func load() async {
        generation += 1
        let token = generation
        error = nil
        do {
            let result: CampaignPlan = try await api.get("/api/campaign-plan", query: [.init(name: "id", value: id)])
            guard result.campaignId == id, !result.assignments.isEmpty else { throw MailError.unexpected }
            guard token == generation, !Task.isCancelled else { return }
            plan = result
        } catch {
            guard token == generation, !Task.isCancelled else { return }
            plan = nil
            self.error = error is URLError ? "Can’t reach the mini. Check your Tailscale connection." : error.localizedDescription
        }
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
