import SwiftUI

/// Route pushed inside the Scheduled sends stack.
struct SendProposalRoute: Hashable { var id: String }

/// "Awaiting your approval" rows at the top of Scheduled sends, mirroring the
/// desktop Scheduled view (src/components/mail/SendProposals.tsx).
struct SendProposalsSection: View {
    let proposals: SendProposalsStore
    var body: some View {
        if let error = proposals.listState.error, proposals.pending.isEmpty {
            Section("Awaiting your approval") {
                Label(error, systemImage: "exclamationmark.circle").foregroundStyle(.red)
                Button("Try again") { Task { await proposals.load() } }
            }
        } else if !proposals.pending.isEmpty {
            Section {
                ForEach(proposals.pending) { proposal in
                    NavigationLink(value: SendProposalRoute(id: proposal.id)) {
                        SendProposalRow(proposal: proposal)
                    }
                    .accessibilityIdentifier("sendProposal-\(proposal.id)")
                }
            } header: {
                Text("Awaiting your approval")
            } footer: {
                Text("Proposed by an agent. Nothing is scheduled until you approve.")
            }
        }
    }
}

private struct SendProposalRow: View {
    let proposal: SendProposal
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Label("\(proposal.emailCountText) to send", systemImage: "checkmark.shield")
                .font(.headline)
            Text(SendProposalFormat.when(proposal.sendDate, raw: proposal.sendAt))
                .font(.subheadline).monospacedDigit()
            if let note = proposal.note, !note.isEmpty {
                Text("“\(note)”").font(.footnote).foregroundStyle(.secondary).lineLimit(2)
            }
            Text("Expires \(SendProposalFormat.when(proposal.expiryDate, raw: proposal.expiresAt))")
                .font(.caption).foregroundStyle(.secondary).monospacedDigit()
        }
        .padding(.vertical, 4)
    }
}

/// Every item with its full recipient set (never truncated: this is the last
/// place a wrong address is visible), a keep/skip checkbox each, and the
/// approve/reject decision. The approval echoes the digest of the proposal on
/// screen; nothing here computes one.
struct SendProposalDetailView: View {
    let proposals: SendProposalsStore
    let id: String
    @State private var skipped: Set<Int> = []
    @State private var shownDigest: String?
    @State private var confirmApprove: SendProposal?
    @State private var confirmReject: SendProposal?
    @State private var error: String?
    @State private var decidedTick = 0

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    private static let top = "proposalTop"

    private var proposal: SendProposal? { proposals.proposal(id) }
    private func reveal(_ scroll: ScrollViewProxy) {
        withAnimation(reduceMotion ? nil : .snappy) { scroll.scrollTo(Self.top, anchor: .top) }
    }
    private var outcome: SendProposalOutcome? { proposals.outcomes[id] }

    var body: some View {
        ScrollViewReader { scroll in
        MailForm {
            if let proposal {
                header(proposal).id(Self.top)
                if let outcome {
                    Section {
                        Label(outcome.summary, systemImage: outcome.hasProblems ? "exclamationmark.triangle.fill" : "checkmark.circle.fill")
                            .foregroundStyle(outcome.hasProblems ? Color.orange : Color.green)
                            .accessibilityIdentifier("proposalOutcome")
                    } footer: {
                        if outcome.hasProblems {
                            Text("Changed drafts were not scheduled. Ask the agent to propose them again after review.")
                        }
                    }
                }
                if let error {
                    Section {
                        Label(error, systemImage: "exclamationmark.circle").foregroundStyle(.red)
                            .accessibilityIdentifier("proposalError")
                    }
                }
                ForEach(proposal.items) { item in
                    itemSection(item, editable: proposal.isApprovable(), showOutcome: proposal.status == "approved")
                }
            } else if let failure = proposals.detailStates[id]?.error {
                ContentUnavailableView {
                    Label("Proposal unavailable", systemImage: "exclamationmark.circle")
                } description: { Text(failure) } actions: {
                    Button("Try again") { Task { await proposals.loadDetail(id) } }
                }
            } else {
                Section {
                    ForEach(0..<3, id: \.self) { _ in
                        VStack(alignment: .leading, spacing: 6) {
                            Text("Proposed email subject line")
                            Text("recipient@example.com, another@example.com")
                        }.redacted(reason: .placeholder)
                    }
                } footer: { Text("Loading the proposal from the mini…") }
            }
        }
        // A decision is usually made from mid-list; its outcome (or refusal) sits
        // under the header, so bring it into view instead of leaving it off-screen.
        .onChange(of: decidedTick) { _, _ in reveal(scroll) }
        .onChange(of: error) { _, value in if value != nil { reveal(scroll) } }
        }
        .navigationTitle("Review proposal")
        .navigationBarTitleDisplayMode(.inline)
        .navigationBarBackButtonHidden(proposals.mutating)
        // The campaign review's compact trailing glass capsule, kept in the safe
        // content area: a scrolled Duo navigation bar drops its trailing items.
        .safeAreaInset(edge: .bottom) {
            if let proposal, proposal.isApprovable() { actions(proposal) }
        }
        .task { await proposals.loadDetail(id) }
        .refreshable { if !proposals.mutating { await proposals.loadDetail(id) } }
        .onChange(of: proposal?.proposalSha256, initial: true) { _, digest in
            // A different version on screen is a different review: start the ticks over.
            if digest != shownDigest { skipped = []; shownDigest = digest }
        }
        .sensoryFeedback(.success, trigger: decidedTick)
    }

    @ViewBuilder private func header(_ p: SendProposal) -> some View {
        Section {
            VStack(alignment: .leading, spacing: 6) {
                Text("\(p.emailCountText) proposed to send").font(.headline)
                Text(SendProposalFormat.when(p.sendDate, raw: p.sendAt))
                    .font(.title3.weight(.semibold)).monospacedDigit()
                    .accessibilityIdentifier("proposalSendAt")
                if let note = p.note, !note.isEmpty {
                    Text("“\(note)”").font(.subheadline).foregroundStyle(.secondary).textSelection(.enabled)
                }
            }.padding(.vertical, 2)
            if let status = p.statusText {
                Label(status, systemImage: p.status == "approved" ? "checkmark.seal" : "xmark.circle")
                    .foregroundStyle(.secondary).accessibilityIdentifier("proposalStatus")
            } else if !p.isApprovable() {
                Label("Expired · nothing was scheduled", systemImage: "xmark.circle")
                    .foregroundStyle(.secondary).accessibilityIdentifier("proposalStatus")
            } else if p.nothingSendable {
                Label("Nothing here can send: every draft changed or was deleted after it was proposed. Reject it, or let it expire.",
                      systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.orange).accessibilityIdentifier("proposalNothingSendable")
            }
        } footer: {
            if p.isApprovable() {
                Text("Proposed by an agent · nothing is scheduled until you approve · expires \(SendProposalFormat.when(p.expiryDate, raw: p.expiresAt))")
            }
        }
    }

    @ViewBuilder private func itemSection(_ item: SendProposalItem, editable: Bool, showOutcome: Bool) -> some View {
        let kept = !skipped.contains(item.position)
        Section {
            Button {
                if skipped.contains(item.position) { skipped.remove(item.position) } else { skipped.insert(item.position) }
            } label: {
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    Image(systemName: kept ? "checkmark.circle.fill" : "circle")
                        .font(.title3)
                        .foregroundStyle(kept ? Color.accentColor : Color.secondary)
                        .contentTransition(.symbolEffect(.replace))
                    Text(item.displaySubject).font(.headline).foregroundStyle(.primary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(!editable || proposals.mutating)
            .accessibilityLabel("Send “\(item.displaySubject)”")
            .accessibilityValue(kept ? "Included" : "Skipped")
            .accessibilityAddTraits(.isToggle)
            .accessibilityIdentifier("proposalItem-\(item.position)")
            .sensoryFeedback(.selection, trigger: kept)
            Group {
                AddressLine(title: "From", addresses: [item.from])
                AddressLine(title: "To", addresses: item.to)
                AddressLine(title: "Cc", addresses: item.cc)
                AddressLine(title: "Bcc · hidden recipients", addresses: item.bcc)
                if item.draftChanged == true && item.outcome == nil {
                    Label("This draft changed or was deleted after it was proposed. Approving won’t send it.",
                          systemImage: "exclamationmark.triangle")
                        .font(.footnote).foregroundStyle(.orange)
                        .accessibilityIdentifier("proposalItemChanged-\(item.position)")
                }
                if !item.bodyPreview.isEmpty {
                    Text(item.bodyPreview).font(.footnote).foregroundStyle(.secondary)
                        .textSelection(.enabled)
                }
            }.opacity(kept || !editable ? 1 : 0.5)
            if showOutcome, let outcome = item.outcome {
                VStack(alignment: .leading, spacing: 4) {
                    Label(outcome.title, systemImage: outcome.symbol)
                        .foregroundStyle(outcome.isProblem ? Color.orange : Color.secondary)
                    if let note = item.note, !note.isEmpty {
                        Text(note).font(.footnote).foregroundStyle(.secondary)
                    }
                }.accessibilityElement(children: .combine).accessibilityIdentifier("proposalItemOutcome-\(item.position)")
            }
        }
    }

    private func actions(_ p: SendProposal) -> some View {
        let keep = p.items.count - skipped.count
        return HStack(spacing: 0) {
            Spacer(minLength: 0)
            HStack(spacing: 4) {
                Button { confirmReject = p } label: {
                    Text("Reject all").padding(.horizontal, 14).frame(minHeight: 44).contentShape(Capsule())
                }
                .foregroundStyle(Color.secondary)
                .accessibilityIdentifier("rejectProposal")
                // Each dialog sits on its own button: two on one view and only one presents.
                .confirmationDialog("Reject this proposal?",
                                    isPresented: Binding(get: { confirmReject != nil }, set: { if !$0 { confirmReject = nil } }),
                                    titleVisibility: .visible, presenting: confirmReject) { shown in
                    Button("Reject all", role: .destructive) { Task { await reject(shown) } }
                        .accessibilityIdentifier("confirmRejectProposal")
                    Button("Keep for review", role: .cancel) { }
                } message: { _ in
                    Text("Nothing will be scheduled. The drafts stay in Drafts.")
                }
                if !p.nothingSendable {
                Button { confirmApprove = p } label: {
                    HStack(spacing: 6) {
                        if proposals.mutating { ProgressView() } else { Image(systemName: "checkmark.seal.fill") }
                        Text(approveTitle(p))
                    }
                    .font(.headline)
                    .padding(.horizontal, 16).frame(minHeight: 44).contentShape(Capsule())
                }
                .foregroundStyle(keep > 0 && !proposals.mutating ? Color.accentColor : Color.secondary)
                .disabled(keep == 0)
                .accessibilityHint("Shows a final confirmation before anything is scheduled")
                .accessibilityIdentifier("approveProposal")
                .confirmationDialog("Schedule these emails?",
                                    isPresented: Binding(get: { confirmApprove != nil }, set: { if !$0 { confirmApprove = nil } }),
                                    titleVisibility: .visible, presenting: confirmApprove) { shown in
                    Button(approveTitle(shown)) { Task { await approve(shown) } }
                        .accessibilityIdentifier("confirmApproveProposal")
                    Button("Cancel", role: .cancel) { }
                } message: { shown in
                    Text(approveMessage(shown))
                }
                }
            }
            .buttonStyle(.plain)
            .disabled(proposals.mutating)
            .padding(4).mailGlass(capsule: true)
        }
        .padding(.horizontal, 16).padding(.vertical, 8)
    }

    private func kept(_ p: SendProposal) -> [SendProposalItem] { p.items.filter { !skipped.contains($0.position) } }
    private func approveTitle(_ p: SendProposal) -> String {
        let keep = kept(p).count
        return keep == p.items.count ? "Approve all" : "Approve \(keep)"
    }
    private func approveMessage(_ p: SendProposal) -> String {
        let items = kept(p)
        let recipients = items.reduce(0) { $0 + $1.recipientCount }
        let bcc = items.reduce(0) { $0 + $1.bcc.count }
        let skippedText = skipped.isEmpty ? "" : " \(skipped.count) skipped."
        return "\(items.count) email\(items.count == 1 ? "" : "s") will send \(SendProposalFormat.when(p.sendDate, raw: p.sendAt)) to \(recipients) recipient\(recipients == 1 ? "" : "s"), including \(bcc) Bcc.\(skippedText) A draft changed since it was proposed is not scheduled. The Mac must be awake with CXMail running to send them."
    }

    private func approve(_ shown: SendProposal) async {
        guard !proposals.mutating else { return }
        error = nil
        do {
            try await proposals.approve(shown, skipped: skipped.intersection(shown.items.map(\.position)))
            decidedTick += 1
        } catch {
            // Never resend: show why and reload what the mini now holds.
            self.error = proposals.friendly(error) + " Nothing was resent; review the current state below."
            await proposals.loadDetail(id)
            await proposals.refreshBadge()
        }
    }

    private func reject(_ shown: SendProposal) async {
        guard !proposals.mutating else { return }
        error = nil
        do {
            try await proposals.reject(shown)
            decidedTick += 1
        } catch {
            self.error = proposals.friendly(error) + " Review the current state below."
            await proposals.loadDetail(id)
            await proposals.refreshBadge()
        }
    }
}
