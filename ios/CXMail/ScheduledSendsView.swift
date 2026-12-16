import SwiftUI

struct ScheduleSendView: View {
    let store: MailStore
    let preview: DraftPreview
    let onScheduled: () -> Void
    @State private var date = Calendar.current.nextDate(after: .now, matching: .init(hour: 9), matchingPolicy: .nextTime) ?? .now.addingTimeInterval(3600)
    @State private var confirm = false
    @State private var saving = false
    @State private var attempted = false
    @State private var error: String?
    @State private var showQueue = false
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            MailForm {
                Section {
                    Text(preview.subject.isEmpty ? "(no subject)" : preview.subject).font(.headline)
                    AddressLine(title: "From", addresses: [preview.from])
                    AddressLine(title: "To", addresses: preview.to)
                    AddressLine(title: "Cc", addresses: preview.cc)
                    AddressLine(title: "Bcc · hidden recipients", addresses: preview.bcc)
                }
                Section {
                    Button("In one hour") { date = .now.addingTimeInterval(3600) }
                    Button("Tomorrow at 9 AM") {
                        let tomorrow = Calendar.current.date(byAdding: .day, value: 1, to: .now) ?? .now
                        date = Calendar.current.date(bySettingHour: 9, minute: 0, second: 0, of: tomorrow) ?? tomorrow
                    }
                    DatePicker("Send at", selection: $date, in: Date.now.addingTimeInterval(60)...Date.now.addingTimeInterval(365 * 86400))
                        .accessibilityIdentifier("scheduledDate")
                    Text(TimeZone.current.identifier).font(.caption).foregroundStyle(.secondary)
                } footer: {
                    Text("The mini must be awake and online. If asleep, it will try after waking. Changes to this reviewed draft stop delivery.")
                }.disabled(saving || attempted)
                if let error {
                    Section {
                        Label(error, systemImage: "exclamationmark.circle").foregroundStyle(.red).accessibilityIdentifier("scheduleError")
                        Button("Check Scheduled") { showQueue = true }
                    }
                }
            }
            .navigationTitle("Schedule send").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(saving) }
                ToolbarItem(placement: .confirmationAction) {
                    Button { confirm = true } label: {
                        if saving { ProgressView() } else { Text("Schedule").fontWeight(.semibold) }
                    }.disabled(saving || attempted || date.timeIntervalSinceNow < 30).accessibilityIdentifier("scheduleDraft")
                }
            }
            .confirmationDialog("Schedule this reviewed draft?", isPresented: $confirm, titleVisibility: .visible) {
                Button("Schedule send") { Task { await save() } }.accessibilityIdentifier("confirmSchedule")
                Button("Cancel", role: .cancel) { }
            } message: {
                Text("Send \(date.formatted(date: .complete, time: .shortened)) to \(preview.to.count + preview.cc.count + preview.bcc.count) recipients, including \(preview.bcc.count) Bcc. Only this exact reviewed draft is approved.")
            }
            .sheet(isPresented: $showQueue) { ScheduledSendsView(store: store) }
        }
        .interactiveDismissDisabled(saving)
    }
    private func save() async {
        guard !saving && !attempted else { return }
        saving = true; attempted = true; error = nil
        defer { saving = false }
        switch await store.checkLatestRevision(for: preview.ref, draftId: preview.draftId) {
        case .gone:
            error = "A newer reply was sent. This draft can’t be scheduled."
            return
        case .updated:
            self.error = "This draft was updated. Close Schedule send and review the new version before scheduling."
            return
        case .current: break
        }
        do {
            var body = preview.ref.payload
            body["digest"] = preview.digest
            body["send_at"] = ISO8601DateFormatter().string(from: date)
            if let draftId = preview.draftId, !draftId.isEmpty { body["draft_id"] = draftId }
            let _: ScheduledSend = try await store.api.post("/api/schedule", body: body)
            onScheduled()
        } catch MailError.reviewExpired {
            self.error = "This draft was updated. Close Schedule send and review the new version before scheduling."
        } catch {
            self.error = store.friendly(error) + " Check Scheduled before trying again."
        }
    }
}

/// A desktop schedule is frozen message content, never an IMAP draft the
/// phone may send. The two independent sets of numeric IDs can overlap.
struct DesktopOutbox: Decodable {
    var active: Bool
    var rows: [Entry]

    struct Entry: Decodable, Identifiable {
        var id: Int
        var subject: String
        var recipients: String
        var sendAt: String
        var status: String
        var revision: String?
        var date: Date? {
            let parser = ISO8601DateFormatter()
            parser.formatOptions.insert(.withFractionalSeconds)
            return parser.date(from: sendAt) ?? ISO8601DateFormatter().date(from: sendAt)
        }
        var canCancel: Bool { status == "pending" && revision?.count == 64 }
        var title: String {
            switch status {
            case "pending": "Scheduled"
            case "held": "Waiting to send · Review on Mac"
            case "sending": "Sending · Check Sent if interrupted"
            case "sent": "Sent"
            case "recovered": "Cancelled · Restore on Mac"
            case "failed": "Delivery failed · Review on Mac"
            default: "Check Sent before retrying"
            }
        }
    }
}

enum ScheduleCancellation {
    case phone(ScheduledSend)
    case desktop(DesktopOutbox.Entry)

    var prompt: String {
        switch self {
        case .phone: "The email stays in Drafts. Nothing will be sent by this schedule."
        case .desktop(let item): "Cancel “\(item.subject)” in CXMail on the Mac? This removes its scheduled copy."
        }
    }
    @MainActor func send(using api: APIClient) async throws {
        let result: OK
        switch self {
        case .phone(let item):
            guard item.status == "pending" else { throw MailError.reviewExpired }
            result = try await api.post("/api/scheduled/cancel", body: ["id": item.id])
        case .desktop(let item):
            guard item.canCancel, let revision = item.revision else { throw MailError.reviewExpired }
            result = try await api.post("/api/outbox/desktop/cancel", body: ["id": item.id, "revision": revision])
        }
        guard result.ok else { throw MailError.unexpected }
    }
}

struct ScheduledSendsView: View {
    let store: MailStore
    @State private var rows: [ScheduledSend] = []
    @State private var loading = true
    @State private var error: String?
    @State private var cancelling: ScheduleCancellation?
    @State private var desktop: DesktopOutbox?
    @State private var desktopUnavailable = false
    @State private var generation = 0
    @State private var history = false
    @State private var busy = false
    @State private var path: [SendProposalRoute] = []
    /// Agent proposals awaiting approval. Injected at the root; a sheet opened
    /// outside that environment (the composer's) gets its own copy.
    @Environment(SendProposalsStore.self) private var injectedProposals: SendProposalsStore?
    @State private var ownProposals: SendProposalsStore?
    @Environment(\.dismiss) private var dismiss
    private var proposals: SendProposalsStore? { injectedProposals ?? ownProposals }
    var body: some View {
        NavigationStack(path: $path) {
            MailForm {
                if let proposals { SendProposalsSection(proposals: proposals) }
                if let error {
                    Section {
                        Label(error, systemImage: "exclamationmark.circle").foregroundStyle(.red)
                        Button("Refresh status") { Task { await load() } }
                    }
                }
                Picker("Outbox", selection: $history) {
                    Text("Outbox").tag(false)
                    Text("History").tag(true)
                }
                .pickerStyle(.segmented)
                if loading && rows.isEmpty { ProgressView("Loading scheduled sends…") }
                Section("Mac mini · Phone schedules") {
                    if !loading && error == nil && phoneRows.isEmpty {
                        Text(history ? "No recent deliveries" : "No phone schedules").foregroundStyle(.secondary)
                    }
                    ForEach(phoneRows) { row in
                        deliveryRow(subject: row.subject, recipients: row.recipients, title: row.title,
                                    date: row.date, note: row.note, warning: row.status == "uncertain",
                                    cancellation: row.status == "pending" && error == nil ? .phone(row) : nil,
                                    identifier: "cancelSchedule-\(row.id)")
                    }
                }
                Section("CXMail on Mac mini · Desktop schedules") {
                    if desktopUnavailable {
                        Text("Couldn’t refresh the desktop Outbox. Check CXMail on the Mac.").foregroundStyle(.secondary)
                    } else if desktop?.active == false {
                        Text("The desktop sender hasn’t checked in recently. Keep CXMail open on the Mac.")
                            .font(.footnote).foregroundStyle(.secondary)
                    }
                    if !desktopUnavailable && desktop?.active == true && desktopRows.isEmpty {
                        Text(history ? "No recent deliveries" : "No pending desktop mail").foregroundStyle(.secondary)
                    }
                    ForEach(desktopRows) { row in
                        deliveryRow(subject: row.subject, recipients: row.recipients, title: row.title,
                                    date: row.date, note: nil, warning: ["failed","uncertain"].contains(row.status),
                                    cancellation: row.canCancel && !desktopUnavailable ? .desktop(row) : nil,
                                    identifier: "cancelDesktopSchedule-\(row.id)")
                    }
                }
            }
            .navigationTitle("Outbox").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() }.disabled(busy || proposals?.mutating == true).accessibilityIdentifier("closeScheduled") } }
            .navigationDestination(for: SendProposalRoute.self) { route in
                if let proposals { SendProposalDetailView(proposals: proposals, id: route.id) }
            }
            .refreshable { await load(); await proposals?.load() }
            .task {
                if injectedProposals == nil && ownProposals == nil { ownProposals = SendProposalsStore(api: store.api) }
                if let focus = proposals?.focus { proposals?.focus = nil; path = [SendProposalRoute(id: focus)] }
                while !Task.isCancelled {
                    await load()
                    // Not while a proposal is open: its own detail is the source of truth.
                    if path.isEmpty { await proposals?.load() }
                    do { try await Task.sleep(for: .seconds(10)) } catch { return }
                }
            }
            .confirmationDialog("Cancel scheduled send?", isPresented: Binding(get: { cancelling != nil }, set: { if !$0 { cancelling = nil } }), titleVisibility: .visible) {
                if let row = cancelling {
                    Button("Cancel scheduled send", role: .destructive) { Task { await cancel(row) } }.accessibilityIdentifier("confirmCancelSchedule")
                }
                Button("Keep scheduled", role: .cancel) { cancelling = nil }
            } message: { Text(cancelling?.prompt ?? "") }
        }
        .interactiveDismissDisabled(busy || proposals?.mutating == true)
    }
    private var phoneRows: [ScheduledSend] {
        rows.filter { ["sent", "cancelled"].contains($0.status) == history }
    }
    private var desktopRows: [DesktopOutbox.Entry] {
        desktop?.rows.filter { $0.status == "sent" ? history : !history } ?? []
    }
    private func deliveryRow(subject: String, recipients: String, title: String, date: Date?,
                             note: String?, warning: Bool, cancellation: ScheduleCancellation?,
                             identifier: String) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(subject).font(.headline)
            Text(recipients).font(.subheadline).foregroundStyle(.secondary)
            Label(title, systemImage: warning ? "exclamationmark.circle" : "clock")
                .font(.subheadline).foregroundStyle(warning ? Color.red : Color.secondary)
            if let date {
                Text(date, format: .dateTime.month(.abbreviated).day().hour().minute().timeZone())
                    .font(.subheadline).monospacedDigit()
            }
            if let note { Text(note).font(.footnote).foregroundStyle(.secondary) }
            if let cancellation {
                Button("Cancel scheduled send", role: .destructive) { cancelling = cancellation }
                    .disabled(busy).accessibilityIdentifier(identifier)
            }
        }.padding(.vertical, 4)
    }
    private func load() async {
        generation += 1
        let request = generation
        defer { if request == generation { loading = false } }
        do {
            let phone: [ScheduledSend] = try await store.api.get("/api/scheduled")
            guard request == generation, !Task.isCancelled else { return }
            rows = phone; error = nil
        } catch {
            guard request == generation, !Task.isCancelled else { return }
            self.error = store.friendly(error)
        }
        do {
            let current: DesktopOutbox = try await store.api.get("/api/outbox/desktop")
            guard request == generation, !Task.isCancelled else { return }
            desktop = current; desktopUnavailable = false
        } catch {
            if request == generation, !Task.isCancelled { desktopUnavailable = true }
        }
    }
    private func cancel(_ row: ScheduleCancellation) async {
        guard !busy else { return }
        generation += 1
        busy = true; cancelling = nil
        defer { busy = false }
        do {
            try await row.send(using: store.api)
            // Only companion cancellations have a history row. A cancelled
            // desktop entry is removed by its owner.
            if case .phone = row { history = true }
            await load()
        } catch { self.error = store.friendly(error) + " Refresh status before trying again." }
    }
}
