import SwiftUI

private enum DraftPolling {
    static var interval: Duration {
        #if DEBUG
        if ProcessInfo.processInfo.arguments.contains("--fast-draft-poll") {
            return .milliseconds(400)
        }
        #endif
        return .seconds(3)
    }
}

/// Progress and outcome of a Proposed Reply above the body. A ready proposal
/// only shows here when the person already typed: it then waits to be used.
private struct ProposedReplyBanner: View {
    let state: ProposedReplyState
    let bodyIsEmpty: Bool
    let use: () -> Void
    let dismiss: () -> Void

    var body: some View {
        HStack(alignment: .center, spacing: 10) {
            switch state {
            case .writing:
                ProgressView().accessibilityHidden(true)
                Text("Writing a proposed reply in your voice…")
                    .font(.subheadline.weight(.medium))
                    .frame(maxWidth: .infinity, alignment: .leading)
            case .ready:
                Image(systemName: "wand.and.sparkles").foregroundStyle(Color.accentColor).accessibilityHidden(true)
                Text(bodyIsEmpty ? "Proposed reply is ready." : "Proposed reply is ready. Use it in place of your text?")
                    .font(.subheadline.weight(.medium))
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Button("Use it", action: use).font(.subheadline.weight(.semibold))
                    .frame(minHeight: 44).accessibilityIdentifier("useProposedReply")
            case .failed(_, let message):
                Image(systemName: "exclamationmark.circle").foregroundStyle(.orange).accessibilityHidden(true)
                Text("Couldn’t write a proposed reply. \(message)")
                    .font(.subheadline.weight(.medium))
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            Button(action: dismiss) {
                Image(systemName: "xmark")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                    .frame(minWidth: 44, minHeight: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Dismiss proposed reply")
        }
        .padding(.horizontal, 12).padding(.vertical, 4)
        .background(Color.accentColor.opacity(0.12), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("proposedReplyBanner")
    }
}

private struct DraftUpdateBanner: View {
    let message: String
    let requiresReview: Bool
    let onDismiss: () -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: requiresReview ? "exclamationmark.triangle.fill" : "arrow.triangle.2.circlepath")
                .foregroundStyle(requiresReview ? Color.orange : Color.accentColor)
                .padding(.top, 2)
                .accessibilityHidden(true)
            Text(message)
                .font(.subheadline.weight(.medium))
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityLabel(requiresReview ? "Warning. \(message)" : message)
                .accessibilityIdentifier("draftUpdateMessage")
            Button(action: onDismiss) {
                Image(systemName: "xmark")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                    .frame(minWidth: 44, minHeight: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Dismiss update notice")
        }
        .padding(12)
        .background(
            (requiresReview ? Color.orange : Color.accentColor).opacity(0.12),
            in: RoundedRectangle(cornerRadius: 12, style: .continuous)
        )
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("draftUpdatedBanner")
    }
}

struct ComposerView: View {
    @Bindable var store: MailStore
    @State private var draft: LocalDraft
    @State private var saving = false
    @State private var cancel = false
    @State private var error: String?
    @State private var updateNotice: String?
    @State private var scrollPosition = ScrollPosition()
    @State private var checkingUpdate = false
    @State private var showCopies: Bool
    @State private var context: ComposeContext?
    @State private var contextAccount: String?
    @State private var contextFailed = false
    @State private var contextHeight: CGFloat = 1
    @State private var attachment: DraftAttachment?
    @State private var photos: [ComposePhoto]
    @State private var richText = RichTextController()
    /// The body is a UIKit text view (so it accepts pasted images); it reports focus here.
    @State private var bodyFocused = false
    /// A newer revision of this draft saved elsewhere, waiting on the text choice.
    /// `pendingReview` is non-nil when triggered while saving/reviewing, nil when detected live.
    @State private var newer: NewerRevision?
    struct NewerRevision { let preview: DraftPreview; let pendingReview: Bool? }
    @ScaledMetric(relativeTo: .body) private var labelWidth: CGFloat = 64
    @FocusState private var focus: Field?
    @Environment(\.dismiss) private var dismiss
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.scenePhase) private var scenePhase
    enum Field { case to, cc, bcc, subject, body }

    init(store: MailStore, initial: LocalDraft) {
        self.store = store
        _draft = State(initialValue: initial)
        _showCopies = State(initialValue: !initial.cc.isEmpty || !(initial.bcc ?? "").isEmpty)
        _photos = State(initialValue: store.loadPhotos(initial.photos ?? []) + store.loadFiles(initial.files ?? []))
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    if let newer { newerRevisionChoice(newer) }
                    else if let updateNotice {
                        DraftUpdateBanner(message: updateNotice, requiresReview: false) {
                            self.updateNotice = nil
                        }
                        .padding(.horizontal, 16).padding(.vertical, 12)
                    }
                    headers
                    if let proposal = store.proposedReply, proposal.draftID == draft.id {
                        ProposedReplyBanner(state: proposal, bodyIsEmpty: draft.body.isEmpty) {
                            if case .ready(_, let text) = proposal { draft.body = text }
                            store.proposedReply = nil
                        } dismiss: { store.proposedReply = nil }
                        .padding(.horizontal, 16).padding(.vertical, 12)
                    }
                    writingArea
                    attachments
                    if let error {
                        Label(error, systemImage: "exclamationmark.circle")
                            .font(.subheadline).foregroundStyle(.red)
                            .padding(16).accessibilityIdentifier("composeError")
                    }
                }
            }
            .disabled(saving)
            .scrollPosition($scrollPosition)
            .scrollDismissesKeyboard(.interactively)
            .background(Color.mailPaper)
            .safeAreaInset(edge: .bottom, spacing: 0) {
                if !editing {
                    VStack(spacing: 0) {
                        Divider()
                        HStack {
                            Button { Task { await save(review: false) } } label: {
                                Label("Save draft", systemImage: "square.and.arrow.down")
                                    .font(.subheadline.weight(.medium))
                                    .frame(minHeight: 44)
                            }
                            .disabled(!draft.valid || saving)
                            .accessibilityIdentifier("saveDraft")
                            Spacer(minLength: 0)
                        }
                        .padding(.horizontal, 16)
                    }.background(Color.mailPaper)
                }
            }
            .navigationTitle(draft.revision != nil ? "Edit draft" : draft.reply == nil ? "New message" : "Reply")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { cancel = true }.disabled(saving).accessibilityIdentifier("cancelCompose") }
                ToolbarItem(placement: .confirmationAction) {
                    Button { Task { await save(review: true) } } label: {
                        if saving { ProgressView() } else { Text("Review").bold() }
                    }.disabled(!draft.valid || saving).accessibilityIdentifier("reviewCompose")
                }
                // A keyboard accessory toolbar can drop the navigation actions on Duo.
                ToolbarItem(placement: .topBarTrailing) {
                    if editing {
                        Button("Hide keyboard", systemImage: "keyboard.chevron.compact.down") { focus = nil; bodyFocused = false }
                            .accessibilityIdentifier("hideComposeKeyboard")
                    }
                }
            }
            .interactiveDismissDisabled(draft.hasContent || saving)
            .confirmationDialog("Keep your changes?", isPresented: $cancel, titleVisibility: .visible) {
                Button("Keep on this iPhone") {
                    guard store.keepAttachments(photos, for: draft), store.remember(draft) else { error = store.error; return }
                    store.composer = nil
                    dismiss()
                }
                Button("Discard changes", role: .destructive) {
                    if store.clearDraft(draft) { dismiss() } else { error = store.error }
                }
                Button("Continue writing", role: .cancel) { }
            }
            .sheet(item: $attachment) { item in
                AttachmentView(api: store.api, source: .draft(item)) { failure in
                    attachment = nil
                    error = store.friendly(failure)
                }
            }

            .onChange(of: store.proposedReply, initial: true) { _, value in
                // The proposal fills an untouched body; typed text is never replaced unasked.
                guard case .ready(let id, let text)? = value, id == draft.id, draft.body.isEmpty else { return }
                draft.body = text
                store.proposedReply = nil
            }
            .onDisappear { if store.proposedReply?.draftID == draft.id { store.proposedReply = nil } }
            .onChange(of: draft) { _, value in
                // A saved or discarded composer has been cleared; a late change
                // notification must not reopen it or resurrect its recovered copy.
                guard store.composer?.id == value.id else { return }
                store.composer = value
                if !store.remember(value) { error = store.error }
            }
            .onChange(of: photos) { old, new in
                for photo in new where !old.contains(photo) {
                    do { try store.storePhoto(photo) } catch { self.error = "Couldn’t save an attachment on this phone. Try saving again before leaving." }
                }
                let images = new.filter(\.isImage), files = new.filter { !$0.isImage }
                draft.photos = images.isEmpty ? nil : images.map(\.id)
                draft.files = files.isEmpty ? nil : files.map { DraftFile(id: $0.id, name: $0.name) }
            }
            .task(id: contextKey) { await loadContext() }
            .task(id: "\(draft.id)|\(scenePhase == .active)") {
                guard scenePhase == .active, draft.revision?.draftId != nil else { return }
                while !Task.isCancelled {
                    do { try await Task.sleep(for: DraftPolling.interval) } catch { return }
                    await checkForRemoteUpdate()
                }
            }
            .onChange(of: scenePhase) { old, new in
                if new == .active, old != .active {
                    Task { await checkForRemoteUpdate(checkSameUIDDigest: true) }
                }
            }
            .onChange(of: newer != nil) { _, hasConflict in
                guard hasConflict else { return }
                scrollPosition.scrollTo(edge: .top)
                AccessibilityNotification.Announcement("A newer draft was saved. Choose which version to keep.").post()
            }
            .onChange(of: updateNotice) { _, notice in
                if let notice { AccessibilityNotification.Announcement(notice).post() }
            }
        }
    }

    private var contextKey: String {
        "\(draft.account)|\(draft.revision?.ref.id ?? "")|\(draft.revision?.digest ?? "")"
    }

    private var headers: some View {
        VStack(alignment: .leading, spacing: 0) {
            headerRow("From") {
                if draft.reply == nil, draft.revision == nil, store.snapshot.accounts.count > 1 {
                    Menu {
                        Picker("From address", selection: $draft.account) {
                            ForEach(store.snapshot.accounts) { Text($0.email).tag($0.id) }
                        }
                    } label: {
                        HStack(alignment: .top, spacing: 6) {
                            Text(fromAddress).fixedSize(horizontal: false, vertical: true)
                                .multilineTextAlignment(.leading)
                            Image(systemName: "chevron.down").font(.caption.weight(.semibold))
                                .accessibilityHidden(true)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .fixedSize(horizontal: false, vertical: true)
                    }
                    .accessibilityLabel("From address")
                    .accessibilityValue(fromAddress)
                    .accessibilityIdentifier("composeFrom")
                } else {
                    Text(fromAddress).fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                }
            }
            headerRow("To") {
                recipient("To", text: $draft.to, field: .to, id: "composeTo")
                if !showCopies {
                    Button("Cc/Bcc") { showCopies = true }
                        .font(.subheadline.weight(.medium))
                        .frame(minHeight: 44)
                        .accessibilityLabel("Show Cc and Bcc")
                        .accessibilityIdentifier("showComposeCopies")
                }
            }
            if showCopies {
                headerRow("Cc") { recipient("Cc", text: $draft.cc, field: .cc, id: "composeCc") }
                headerRow("Bcc") {
                    recipient("Bcc", text: Binding(get: { draft.bcc ?? "" }, set: { draft.bcc = $0 }), field: .bcc, id: "composeBcc")
                }
            }
            headerRow("Subject") {
                TextField("Subject", text: $draft.subject, prompt: Text(""), axis: .vertical)
                    .focused($focus, equals: .subject).accessibilityIdentifier("composeSubject")
            }
        }
    }

    private func headerRow<Content: View>(_ title: String, @ViewBuilder content: () -> Content) -> some View {
        let stacked = typeSize.isAccessibilitySize
        let layout = stacked
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4))
            : AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: 12))
        return VStack(spacing: 0) {
            layout {
                Text(title).foregroundStyle(.secondary)
                    .frame(width: stacked ? nil : labelWidth, alignment: .leading)
                    .accessibilityHidden(true)
                layout { content() }
            }
            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            .padding(.horizontal, 16)
            .padding(.vertical, stacked ? 6 : 0)
            Divider()
        }
    }

    private func recipient(_ title: String, text: Binding<String>, field: Field, id: String) -> some View {
        TextField(title, text: text, prompt: Text(""), axis: .vertical)
            .keyboardType(.emailAddress).textInputAutocapitalization(.never).autocorrectionDisabled()
            .focused($focus, equals: field).accessibilityIdentifier(id)
    }

    private var writingArea: some View {
        VStack(alignment: .leading, spacing: 0) {
            if let markup = draft.bodyHtml {
                RichTextEditor(html: Binding(get: { markup }, set: { draft.bodyHtml = $0 }), text: $draft.body,
                               isFocused: $bodyFocused, controller: richText, placeholder: "Write your message…",
                               identifier: "composeBody") { images in
                    if let problem = PhotoEncoder.add(images: images, to: &photos, limit: 10, maxPixel: PhotoEncoder.mailPixels) { error = problem }
                }
            } else {
                PastingTextView(text: $draft.body, isFocused: $bodyFocused, placeholder: "Write your message…",
                                minLines: 3, identifier: "composeBody") { images in
                    if let problem = PhotoEncoder.add(images: images, to: &photos, limit: 10, maxPixel: PhotoEncoder.mailPixels) { error = problem }
                }
            }
            // Between the text and the signature, so it stays in view while typing.
            HStack(spacing: 0) {
                photoControls
                if draft.bodyHtml != nil {
                    Divider().frame(height: 24).padding(.horizontal, 4)
                    RichTextControls(controller: richText)
                }
            }
            .padding(.leading, -12)
            if !photos.isEmpty { PhotoStrip(photos: $photos).padding(.bottom, 8) }
            if let html = displayedContext?.html, !html.isEmpty {
                EmailHTMLView(html: html, height: $contextHeight, inComposer: true)
                    .frame(height: contextHeight)
                    .accessibilityIdentifier("composeSignature")
            } else if contextFailed {
                Button("Reload signature preview", systemImage: "arrow.clockwise") { Task { await loadContext() } }
                    .font(.subheadline)
            }
        }
        .padding(.horizontal, 16)
        .padding(.top, 16)
        .padding(.bottom, 20)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    @ViewBuilder private var attachments: some View {
        if let revision = draft.revision, !revision.attachments.isEmpty {
            Divider()
            VStack(alignment: .leading, spacing: 8) {
                ForEach(revision.attachments.indices, id: \.self) { index in
                    let item = DraftAttachment(index: index, name: revision.attachments[index], ref: revision.ref, digest: revision.digest)
                    Button { focus = nil; bodyFocused = false; attachment = item } label: { AttachmentTile(name: item.name) }
                        .buttonStyle(.plain)
                        .accessibilityLabel(item.name)
                        .accessibilityHint("Preview this attachment")
                }
            }.padding(16)
        }
    }

    private var photoControls: some View {
        PhotoAddControls(photos: $photos, limit: 10, maxPixel: PhotoEncoder.mailPixels, anyFile: true) { error = $0 }
    }

    private var editing: Bool { focus != nil || bodyFocused }

    private var displayedContext: ComposeContext? {
        contextAccount == draft.account ? context : nil
    }

    private var fromAddress: String {
        draft.revision?.from ?? displayedContext?.from
            ?? store.snapshot.accounts.first(where: { $0.id == draft.account })?.email ?? ""
    }

    private func loadContext() async {
        let account = draft.account
        guard !account.isEmpty else { return }
        var query = (draft.revision?.ref ?? draft.reply)?.query ?? [.init(name: "account", value: account)]
        if let revision = draft.revision { query.append(.init(name: "digest", value: revision.digest)) }
        contextFailed = false
        do {
            let value: ComposeContext = try await store.api.get("/api/compose-context", query: query)
            guard !Task.isCancelled, account == draft.account else { return }
            contextHeight = 1
            context = value
            contextAccount = account
        } catch {
            guard !Task.isCancelled, account == draft.account else { return }
            contextFailed = true
        }
    }

    private func checkForRemoteUpdate(checkSameUIDDigest: Bool = false) async {
        guard !saving, !checkingUpdate, attachment == nil,
              let old = draft.revision, let id = old.draftId else { return }
        checkingUpdate = true
        defer { checkingUpdate = false }
        let target: MessageRef
        switch await store.checkLatestRevision(for: old.ref, draftId: id) {
        case .gone:
            error = "A newer reply was sent. Your changes are still saved on this iPhone."
            return
        case .updated(let latest): target = latest
        case .current:
            guard checkSameUIDDigest else { return }
            target = old.ref
        }
        guard checkSameUIDDigest || newer?.preview.ref != target else { return }
        do {
            let preview: DraftPreview = try await store.api.get("/api/draft-preview", query: target.query)
            guard !Task.isCancelled, !saving, draft.revision?.ref == old.ref, draft.revision?.digest == old.digest,
                  preview.ref != old.ref || preview.digest != old.digest else { return }
            if !draft.hasLocalTextEdits {
                guard applyLatestRevision(preview, replaceText: true) else { return }
                newer = nil
                updateNotice = "Updated to the latest version."
            } else {
                updateNotice = nil
                newer = NewerRevision(preview: preview, pendingReview: nil)
            }
        } catch {
            // Transient fetch failure during background check: keep current edits untouched.
        }
    }

    private func save(review: Bool) async {
        guard !saving else { return }
        guard store.keepAttachments(photos, for: draft) else { error = store.error; return }
        focus = nil; bodyFocused = false; saving = true; error = nil
        if newer != nil, draft.revision?.draftId != nil {
            saving = false
            await followNewerRevision(review: review)
            return
        }
        var follow = false
        do {
            let result = try await store.saveDraft(draft)
            dismiss()
            // Wait for the composer to dismiss before presenting the review sheet.
            if let ref = result.draft, let old = draft.revision?.ref, store.selected == old {
                store.selected = ref
            }
            if review, let ref = result.draft {
                store.notice = result.result
                if store.selected != ref {
                    Task { @MainActor in try? await Task.sleep(for: .milliseconds(400)); store.review = ref }
                }
            } else { store.notice = draft.revision == nil ? "Saved to Drafts on the mini." : result.result ?? "Draft updated." }
            Task { await store.load() }
        } catch MailError.draftUnavailable where draft.revision?.draftId != nil {
            // The revision this edit started from was replaced. Follow the draft, never guess.
            follow = true
        } catch {
            self.error = store.friendly(error) + " Your changes are still saved on this iPhone. If the connection dropped while saving, check Drafts before trying again."
        }
        saving = false
        if follow { await followNewerRevision(review: review) }
    }

    /// Finds the draft's latest revision by its stable id. Identical text saves straight
    /// onto it; different text asks which to keep. Photos and files always come along.
    private func followNewerRevision(review: Bool) async {
        guard let old = draft.revision, let id = old.draftId else { return }
        do {
            let latest: MessageRef = try await store.api.get("/api/draft-link", query: [.init(name: "id", value: id)])
            guard latest != old.ref else {
                error = MailError.draftUnavailable.localizedDescription + " Your changes are still saved on this iPhone."
                return
            }
            let preview: DraftPreview = try await store.api.get("/api/draft-preview", query: latest.query)
            let found = NewerRevision(preview: preview, pendingReview: review)
            if draft.matches(preview) { await rebase(onto: found, keepLatestText: false) } else { newer = found }
        } catch {
            self.error = "This draft was updated somewhere else and its latest version couldn’t be opened: "
                + store.friendly(error) + " Your changes are still saved on this iPhone."
        }
    }

    /// Shown inline, not as a dialog: a dialog inside this sheet can leave the sheet
    /// stuck on screen when the save that follows closes it.
    private func newerRevisionChoice(_ found: NewerRevision) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Label("A newer draft was saved", systemImage: "exclamationmark.triangle.fill")
                .font(.subheadline.weight(.semibold))
            Text(photos.isEmpty
                 ? "Choose which recipients, subject and message to keep."
                 : "Choose which recipients, subject and message to keep. Your added photos and files stay attached either way.")
                .font(.subheadline).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) { choiceButtons(found) }
                VStack(alignment: .leading, spacing: 8) { choiceButtons(found) }
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.orange.opacity(0.12), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .padding(.horizontal, 16).padding(.vertical, 12)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("newerRevisionChoice")
    }

    @ViewBuilder private func choiceButtons(_ found: NewerRevision) -> some View {
        Button("Use newer version") { Task { await rebase(onto: found, keepLatestText: true) } }
            .buttonStyle(.bordered).disabled(saving)
            .accessibilityIdentifier("keepLatestText")
            .accessibilityHint("Replaces your recipients, subject and message on this iPhone.")
        Button("Keep my edits") { Task { await rebase(onto: found, keepLatestText: false) } }
            .buttonStyle(.bordered).disabled(saving)
            .accessibilityIdentifier("useMyText")
            .accessibilityHint("Uses your recipients, subject and message when saving.")
    }

    private func applyLatestRevision(_ p: DraftPreview, replaceText: Bool) -> Bool {
        guard let old = draft.revision else { return false }
        var next = draft
        next.revision = DraftRevision(
            ref: p.ref, digest: p.digest, from: p.from.email,
            attachments: p.attachments, draftId: p.draftId ?? old.draftId,
            baseline: DraftBaseline(preview: p)
        )
        if replaceText {
            next.to = p.to.map(\.email).joined(separator: ", ")
            next.cc = p.cc.map(\.email).joined(separator: ", ")
            next.bcc = p.bcc.map(\.email).joined(separator: ", ")
            next.subject = p.subject
            next.body = p.editText ?? ""
            next.bodyHtml = p.editHtml
            showCopies = !next.cc.isEmpty || !(next.bcc ?? "").isEmpty
        }
        guard store.remember(next) else { error = store.error; return false }
        draft = next
        return true
    }

    private func rebase(onto found: NewerRevision, keepLatestText: Bool) async {
        guard applyLatestRevision(found.preview, replaceText: keepLatestText) else { return }
        newer = nil
        if let review = found.pendingReview {
            await save(review: review)
        } else {
            updateNotice = keepLatestText ? "Updated to the latest version." : "Kept your edits on top of the latest version."
        }
    }
}

struct ReviewView: View {
    let store: MailStore
    let ref: MessageRef
    var initialDraftId: String? = nil
    var embedded = false
    @State private var activeRef: MessageRef
    @State private var activeDraftId: String?
    @State private var preview: DraftPreview?
    @State private var html: String?
    @State private var height: CGFloat = 240
    @State private var error: String?
    @State private var updateNotice: String?
    @State private var scrollPosition = ScrollPosition()
    @State private var updateRequiresReview = false
    @State private var loading = true
    @State private var refreshing = false
    @State private var sending = false
    @State private var attempted = false
    @State private var confirm = false
    @State private var confirmingPreview: DraftPreview?
    @State private var schedule = false
    @State private var scheduled = false
    @State private var attachment: DraftAttachment?
    @State private var reviewExpired = false
    @State private var currentSchedule: ScheduledSend?
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var scenePhase

    init(store: MailStore, ref: MessageRef, initialDraftId: String? = nil, embedded: Bool = false) {
        self.store = store
        self.ref = ref
        self.initialDraftId = initialDraftId
        self.embedded = embedded
        _activeRef = State(initialValue: ref)
        _activeDraftId = State(initialValue: initialDraftId)
    }

    var body: some View {
        Group {
            if embedded { content }
            else { NavigationStack { content.toolbar { ToolbarItem(placement: .cancellationAction) { Button("Done") { dismiss() }.disabled(sending) } } } }
        }
        .task(id: ref) {
            activeRef = ref
            activeDraftId = initialDraftId
            updateNotice = nil
            updateRequiresReview = false
            await load(target: ref, followLink: true)
        }
        .task(id: "\(ref.id)|\(scenePhase == .active)") {
            guard scenePhase == .active else { return }
            while !Task.isCancelled {
                do { try await Task.sleep(for: DraftPolling.interval) } catch { return }
                await checkForUpdate(checkSameUIDDigest: false)
            }
        }
        .onChange(of: scenePhase) { old, new in
            if new == .active, old != .active {
                Task { await checkForUpdate(checkSameUIDDigest: true) }
            }
        }
        .sheet(isPresented: $schedule, onDismiss: { Task { await load(followLink: true) } }) {
            if let preview {
                ScheduleSendView(store: store, preview: preview) {
                    schedule = false; attempted = true
                }
            }
        }
        .sheet(isPresented: $scheduled, onDismiss: { Task { await load(followLink: true) } }) { ScheduledSendsView(store: store) }
        .sheet(item: $attachment) { item in
            AttachmentView(api: store.api, source: .draft(item)) { failure in
                attachment = nil
                switch failure {
                case .draftUnavailable:
                    Task {
                        if case .updated(let latest) = await store.checkLatestRevision(for: item.ref, draftId: activeDraftId ?? preview?.draftId) {
                            await refreshToLatest(latest, reason: "Updated to the latest version of this draft.", requiresReview: false)
                        } else {
                            await store.refreshAfterMissingDraft(item.ref, presented: ref)
                        }
                    }
                default:
                    reviewExpired = true
                    error = store.friendly(failure)
                }
            }
        }
    }
    private var content: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                if let updateNotice {
                    DraftUpdateBanner(message: updateNotice, requiresReview: updateRequiresReview) {
                        self.updateNotice = nil
                    }
                    .padding(.horizontal, 20)
                }
                if let preview {
                    VStack(alignment: .leading, spacing: 16) {
                        Text(preview.subject.isEmpty ? "(no subject)" : preview.subject).font(.title2.bold()).textSelection(.enabled)
                        AddressLine(title: "From", addresses: [preview.from])
                        AddressLine(title: "To", addresses: preview.to)
                        AddressLine(title: "Cc", addresses: preview.cc)
                        AddressLine(title: "Bcc · hidden recipients", addresses: preview.bcc).accessibilityIdentifier("reviewBcc")
                        if let blocked = preview.blockedReason { Label(blocked, systemImage: "exclamationmark.shield").foregroundStyle(.red) }
                        if reviewExpired, let error {
                            Label(error, systemImage: "exclamationmark.circle").foregroundStyle(.red)
                                .accessibilityIdentifier("sendError")
                            Button("Refresh review") { Task { await load(followLink: true) } }
                        }
                        if let editable = preview.editText, currentSchedule == nil {
                            Button("Edit draft", systemImage: "square.and.pencil") {
                                if let recovered = store.edit(for: preview) {
                                    openEditor(recovered)
                                    return
                                }
                                openEditor(LocalDraft(
                                    account: preview.accountId,
                                    to: preview.to.map(\.email).joined(separator: ", "),
                                    cc: preview.cc.map(\.email).joined(separator: ", "),
                                    subject: preview.subject, body: editable,
                                    revision: .init(ref: preview.ref, digest: preview.digest,
                                                    from: preview.from.email, attachments: preview.attachments,
                                                    draftId: preview.draftId ?? activeDraftId,
                                                    baseline: DraftBaseline(preview: preview)),
                                    bcc: preview.bcc.map(\.email).joined(separator: ", "),
                                    bodyHtml: preview.editHtml
                                ))
                            }
                            .disabled(reviewExpired || loading || refreshing || sending || attempted)
                            .accessibilityIdentifier("editReviewedDraft")
                        }
                        if !preview.attachments.isEmpty {
                            VStack(alignment: .leading, spacing: 8) {
                                Text("Attachments").font(.footnote.weight(.semibold)).foregroundStyle(.secondary)
                                ForEach(preview.attachments.indices, id: \.self) { index in
                                    let item = DraftAttachment(
                                        index: index, name: preview.attachments[index], ref: preview.ref, digest: preview.digest
                                    )
                                    Button { attachment = item } label: { AttachmentTile(name: item.name) }
                                        .buttonStyle(.plain)
                                        .disabled(reviewExpired || loading || refreshing || sending)
                                        .accessibilityLabel(item.name)
                                        .accessibilityHint("Preview this attachment")
                                        .accessibilityIdentifier("reviewAttachment-\(index)")
                                }
                            }
                            .frame(maxWidth: 340, alignment: .leading)
                        }
                        Label("Remote images blocked", systemImage: "eye.slash").font(.caption).foregroundStyle(.secondary)
                        if let currentSchedule {
                            Button { scheduled = true } label: {
                                Label {
                                    if let date = currentSchedule.date { Text("Scheduled for \(date.formatted(date: .abbreviated, time: .shortened))") }
                                    else { Text(currentSchedule.title) }
                                } icon: { Image(systemName: "clock") }
                            }.accessibilityIdentifier("reviewSchedule")
                        }
                    }.padding(.horizontal, 20)
                    if let html { EmailHTMLView(html: html, height: $height).frame(height: height) }
                }
                if loading { ProgressView("Fetching draft from the mini…").frame(maxWidth: .infinity).padding(20) }
                if let error, !reviewExpired {
                    VStack(alignment: .leading, spacing: 12) {
                        Label(error, systemImage: "exclamationmark.circle").foregroundStyle(.red).accessibilityIdentifier("sendError")
                        Button("Refresh review") { Task { await load(followLink: true) } }.disabled(sending)
                    }.padding(20)
                }
            }.padding(.vertical, 20)
        }
        .scrollPosition($scrollPosition)
        .sensoryFeedback(.warning, trigger: updateRequiresReview) { _, requiresReview in requiresReview }
        .navigationTitle("Review before sending").navigationBarTitleDisplayMode(.inline)
        .safeAreaInset(edge: .bottom) {
            HStack {
                Spacer(minLength: 0)
                HStack(spacing: 0) {
                    Button(action: confirmSend) {
                        ZStack {
                            if sending { ProgressView() }
                            else { Image(systemName: "paperplane.fill").font(.title3) }
                        }.frame(width: 48, height: 44).contentShape(Rectangle())
                    }
                    .disabled(!canSend)
                    .accessibilityLabel(sending ? "Sending…" : "Send now")
                    .accessibilityHint("Review the final confirmation before sending")
                    .accessibilityIdentifier("sendReviewedDraft")
                    Divider().frame(height: 20).padding(.horizontal, 4)
                    Menu {
                        Button("Send now", systemImage: "paperplane", action: confirmSend).disabled(!canSend)
                        Button("Schedule send…", systemImage: "clock") { schedule = true }.disabled(!canSend)
                        Button("Scheduled sends", systemImage: "clock.arrow.circlepath") { scheduled = true }
                    } label: {
                        Image(systemName: "chevron.down").font(.subheadline.weight(.semibold)).frame(width: 44, height: 44).contentShape(Rectangle())
                    }
                    .disabled(sending).accessibilityLabel("Send options").accessibilityIdentifier("sendOptions")
                }
                .buttonStyle(.plain).foregroundStyle(Color.accentColor)
                .padding(4).mailGlass(capsule: true)
            }.padding(.horizontal, 16).padding(.vertical, 8)
        }
        .interactiveDismissDisabled(sending)
        .confirmationDialog(updateRequiresReview ? "Send this updated draft?" : "Send this reviewed draft?",
                            isPresented: $confirm, titleVisibility: .visible, presenting: confirmingPreview) { approved in
            Button("Send now") { Task { await send(approved) } }.accessibilityIdentifier("confirmSend")
            Button("Cancel", role: .cancel) { }
        } message: { approved in
            Text("From \(approved.from.email) to \(approved.to.count + approved.cc.count + approved.bcc.count) recipients, including \(approved.bcc.count) Bcc. This sends immediately.")
        }
    }
    private var canSend: Bool { !loading && !refreshing && !sending && !attempted && !reviewExpired && currentSchedule == nil && preview?.sendable == true && html != nil }
    private func confirmSend() {
        guard canSend, let preview else { return }
        confirmingPreview = preview
        confirm = true
    }
    private func openEditor(_ draft: LocalDraft) {
        guard store.composer == nil else { return }
        if store.review == nil {
            store.composer = draft
        } else {
            store.review = nil
            store.clearLinkedReview()
            Task { @MainActor in
                try? await Task.sleep(for: .milliseconds(400))
                if store.composer == nil { store.composer = draft }
            }
        }
    }

    private func load(target: MessageRef? = nil, followLink: Bool = true) async {
        loading = true; error = nil; html = nil; preview = nil; attempted = false; reviewExpired = false; currentSchedule = nil
        defer { loading = false }
        var destination = target ?? activeRef
        if followLink, let activeDraftId {
            switch await store.checkLatestRevision(for: destination, draftId: activeDraftId) {
            case .updated(let latest): destination = latest
            case .gone:
                guard !Task.isCancelled else { return }
                await store.refreshAfterMissingDraft(destination, presented: ref)
                return
            case .current: break
            }
        }
        do {
            let p: DraftPreview = try await store.api.get("/api/draft-preview", query: destination.query)
            let body = try await store.api.html("/api/draft-body", query: p.ref.query + [.init(name: "digest", value: p.digest)])
            let queue: [ScheduledSend] = try await store.api.get("/api/scheduled")
            guard !Task.isCancelled else { return }
            activeRef = p.ref
            if let id = p.draftId { activeDraftId = id }
            preview = p; html = body; currentSchedule = queue.first { $0.ref == p.ref && $0.active }
        } catch MailError.draftUnavailable {
            guard !Task.isCancelled else { return }
            if followLink, case .updated(let latest) = await store.checkLatestRevision(for: destination, draftId: activeDraftId) {
                await load(target: latest, followLink: false)
            } else {
                await store.refreshAfterMissingDraft(destination, presented: ref)
            }
        } catch { if !Task.isCancelled { self.error = store.friendly(error) } }
    }

    private func checkForUpdate(checkSameUIDDigest: Bool) async {
        guard !loading, !refreshing, !sending, !schedule, !scheduled, attachment == nil,
              let currentPreview = preview else { return }
        let currentRef = activeRef
        let currentDraftId = activeDraftId ?? currentPreview.draftId
        let revision = await store.checkLatestRevision(for: currentRef, draftId: currentDraftId)
        guard !Task.isCancelled, !loading, !refreshing, !sending, !schedule, !scheduled, attachment == nil,
              activeRef == currentRef, preview?.digest == currentPreview.digest else { return }
        if revision == .gone {
            confirm = false
            reviewExpired = true
            await store.refreshAfterMissingDraft(currentRef, presented: ref)
            return
        }
        if case .updated(let latest) = revision {
            await refreshToLatest(latest, reason: "Updated to the latest version of this draft.", requiresReview: false)
            return
        }
        guard checkSameUIDDigest else { return }
        refreshing = true
        var followedLatest: MessageRef?
        var shouldClearMissing = false
        do {
            let p: DraftPreview = try await store.api.get("/api/draft-preview", query: currentRef.query)
            guard !Task.isCancelled, activeRef == currentRef else { refreshing = false; return }
            if let id = p.draftId { activeDraftId = id }
            if p.digest != currentPreview.digest {
                let body = try await store.api.html("/api/draft-body", query: p.ref.query + [.init(name: "digest", value: p.digest)])
                let queue: [ScheduledSend] = try await store.api.get("/api/scheduled")
                guard !Task.isCancelled, activeRef == currentRef else { refreshing = false; return }
                confirm = false
                preview = p; html = body; height = 240
                currentSchedule = queue.first { $0.ref == p.ref && $0.active }
                error = nil; reviewExpired = false; attempted = false
                announceRevisionUpdate("Updated to the latest version of this draft.", requiresReview: false)
            }
        } catch MailError.draftUnavailable {
            guard !Task.isCancelled, activeRef == currentRef else { refreshing = false; return }
            if case .updated(let latest) = await store.checkLatestRevision(for: currentRef, draftId: activeDraftId ?? currentDraftId) {
                followedLatest = latest
            } else {
                shouldClearMissing = true
            }
        } catch {
            // Transient network error while checking in the background: keep current review intact.
        }
        refreshing = false
        if let followedLatest {
            await refreshToLatest(followedLatest, reason: "Updated to the latest version of this draft.", requiresReview: false)
        } else if shouldClearMissing {
            await store.refreshAfterMissingDraft(currentRef, presented: ref)
        }
    }

    private func refreshToLatest(_ latest: MessageRef, reason: String, requiresReview: Bool) async {
        guard !refreshing else { return }
        refreshing = true
        defer { refreshing = false }
        confirm = false
        let previousRef = activeRef
        do {
            let p: DraftPreview = try await store.api.get("/api/draft-preview", query: latest.query)
            let body = try await store.api.html("/api/draft-body", query: p.ref.query + [.init(name: "digest", value: p.digest)])
            let queue: [ScheduledSend] = try await store.api.get("/api/scheduled")
            guard !Task.isCancelled else { return }
            activeRef = p.ref
            if let id = p.draftId { activeDraftId = id }
            preview = p; html = body; height = 240
            currentSchedule = queue.first { $0.ref == p.ref && $0.active }
            error = nil; reviewExpired = false; attempted = false
            announceRevisionUpdate(reason, requiresReview: requiresReview)
            if previousRef != p.ref {
                Task { await store.load() }
            }
        } catch {
            guard !Task.isCancelled else { return }
            if requiresReview {
                reviewExpired = true
                self.error = "This draft was updated. Refresh to review the new version before sending."
            }
        }
    }

    private func announceRevisionUpdate(_ message: String, requiresReview: Bool) {
        updateNotice = message
        updateRequiresReview = requiresReview
        scrollPosition.scrollTo(edge: .top)
        AccessibilityNotification.Announcement(message).post()
    }

    private func send(_ preview: DraftPreview) async {
        guard canSend, self.preview?.ref == preview.ref, self.preview?.digest == preview.digest else { return }
        sending = true; attempted = true; error = nil
        defer { sending = false }
        do {
            let outcome = try await store.sendReviewedDraft(preview, draftId: activeDraftId)
            switch outcome {
            case .sent(let result):
                store.review = nil; store.clearLinkedReview()
                if store.selected == preview.ref || store.selected == ref { store.selected = nil }
                dismiss(); store.notice = result.draftRemoved ? "Sent." : result.note ?? "Sent. Check Drafts on the Mac for the remaining copy."
                await store.load()
            case .superseded(let latest):
                await refreshToLatest(
                    latest,
                    reason: "This draft was updated. Review the new version before sending.",
                    requiresReview: true
                )
            case .missing:
                await store.refreshAfterMissingDraft(preview.ref, presented: ref)
            }
        } catch MailError.reviewExpired {
            reviewExpired = true
            self.error = "This draft was updated. Review the new version before sending."
        } catch {
            // Never silently retry a send: a dropped reply may follow successful SMTP.
            self.error = store.friendly(error) + " Check Sent before trying again. Refresh the review to continue."
        }
    }
}
