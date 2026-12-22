import SwiftUI

struct ReaderView: View {
    @Bindable var store: MailStore
    let ref: MessageRef
    var split = false
    var showsSidebar = false
    @State private var webLoading = true
    @State private var message: MailMessage?
    @State private var html: String?
    @State private var height: CGFloat = 240
    @State private var images = false
    @State private var imageGeneration = 0
    @State private var updatingImageTrust = false
    @State private var loading = true
    @State private var error: String?
    @State private var showThread = false
    @State private var attachment: AttachmentSource?
    @State private var move = false
    @State private var trash = false
    @State private var details = false
    @State private var agentRun: AgentModeRun?
    @Environment(\.dismiss) private var dismiss
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        Group {
            if let message {
                ScrollView {
                    VStack(alignment: .leading, spacing: 12) {
                        messageHeader(message)
                        if let agentRun {
                            AgentModeBanner(
                                run: agentRun,
                                onOpenSession: { url in Task { await store.openValidatedSessionURL(url) } },
                                onReviewDraft: { draftId in store.openDraft(id: draftId) },
                                // The run's draft belongs to the message it answered; a run
                                // reached through thread fallback offers no draft here.
                                offersDraft: agentRun.messageRef == ref
                            )
                        }
                        if let bodyError = message.bodyError {
                            bodyFailure(bodyError)
                        } else if message.hasHtml == true {
                            if message.imagePolicy?.hasRemoteImages != false {
                                HStack(spacing: 8) {
                                    if !images {
                                        Text("Images blocked").font(.caption).foregroundStyle(.secondary)
                                        Button("Show images") { Task { await loadImages() } }
                                            .font(.caption.weight(.medium)).frame(minHeight: 44).accessibilityIdentifier("showImages")
                                    }
                                    Spacer(minLength: 8)
                                    Menu {
                                        if message.imagePolicy?.senderTrusted == true {
                                            Button("Stop trusting this sender", role: .destructive) { Task { await setImageTrust(false) } }
                                        } else {
                                            Button("Always trust this sender") { Task { await setImageTrust(true) } }
                                                .disabled(message.imagePolicy?.authentication.status != "passed" || message.imagePolicy?.suspicious != false)
                                        }
                                    } label: { Image(systemName: "photo").frame(minWidth: 44, minHeight: 44) }
                                    .accessibilityLabel("Sender image settings").accessibilityIdentifier("senderImageSettings").disabled(updatingImageTrust)
                                }.padding(.horizontal, 20)
                                if !images, message.imagePolicy?.senderTrusted == true, let reason = message.imagePolicy?.blockedReason {
                                    Text(reason).font(.caption).foregroundStyle(.secondary).padding(.horizontal, 20)
                                }
                            }
                            if let html {
                                EmailHTMLView(html: html, images: images, height: $height, onLoaded: { webLoading = false })
                                    .frame(height: height)
                                    .overlay { if webLoading { ProgressView().padding(16).background(.regularMaterial, in: Capsule()) } }
                                    .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                                    .padding(.horizontal, 12)
                            } else if loading {
                                ProgressView("Loading message…").frame(maxWidth: .infinity).padding(32)
                            } else { bodyFailure(error ?? "We couldn’t load this message.") }
                        } else if let text = message.plainText, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                            Text(text).font(.body).textSelection(.enabled).padding(.horizontal, 20).padding(.vertical, 8)
                        } else if loading {
                            ProgressView("Loading message…").frame(maxWidth: .infinity).padding(32)
                        } else {
                            ContentUnavailableView("Empty message", systemImage: "envelope.open", description: Text("This email has no message content."))
                        }
                        if let items = message.receivedAttachments, !items.isEmpty {
                            VStack(alignment: .leading, spacing: 8) {
                                Text("Attachments").font(.footnote.weight(.semibold)).foregroundStyle(.secondary)
                                    .accessibilityAddTraits(.isHeader)
                                ForEach(items) { item in
                                    Button { attachment = .received(item, message.ref) } label: { AttachmentTile(name: item.name) }
                                        .buttonStyle(.plain)
                                        .accessibilityLabel(item.name)
                                        .accessibilityIdentifier("receivedAttachment-\(item.index)")
                                }
                            }.padding(16).frame(maxWidth: .infinity, alignment: .leading)
                        } else if let names = message.attachmentNames, !names.isEmpty {
                            VStack(alignment: .leading, spacing: 8) {
                                ForEach(Array(names.enumerated()), id: \.offset) { _, name in
                                    Label(name, systemImage: "paperclip").font(.footnote).textSelection(.enabled)
                                }
                                Text("Refresh to check attachment availability.").font(.caption2).foregroundStyle(.secondary)
                            }.padding(16).frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }.padding(.top, split ? 16 : 0).padding(.bottom, 8)
                }
                .background(Color.mailCanvas)
                .refreshable { await load() }
                .safeAreaInset(edge: .bottom, spacing: 0) { actionBar(message).disabled(store.pending.contains(message.id)) }
                .sheet(isPresented: $move) { MoveView(store: store, message: message) }
                .sheet(item: $attachment) { source in
                    AttachmentView(api: store.api, source: source)
                }
                .sheet(isPresented: $showThread) {
                    NavigationStack {
                        List(message.thread ?? []) { member in
                            Button { showThread = false; store.selected = member.ref } label: { MessageRow(message: member, sent: false) }.buttonStyle(.plain)
                        }
                        .navigationTitle("Conversation").navigationBarTitleDisplayMode(.inline)
                        .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { showThread = false } } }
                    }.presentationDetents([.medium, .large])
                }
                .confirmationDialog("Move this message to Trash?", isPresented: $trash, titleVisibility: .visible) {
                    Button("Move to Trash", role: .destructive) { Task { if await store.action("trash", message) { dismiss() } } }
                } message: { Text("You can recover it from Trash on the Mac.") }
            } else if loading { ProgressView("Loading message…") }
            else {
                ContentUnavailableView { Label("Message unavailable", systemImage: "envelope.badge") } description: { Text(error ?? "Try refreshing the inbox.") } actions: { Button("Try again") { Task { await load() } } }
            }
        }
        .navigationTitle("").navigationBarTitleDisplayMode(.inline)
        .toolbar(split && !showsSidebar ? .hidden : .visible, for: .navigationBar)
        .onChange(of: ref) { attachment = nil; agentRun = nil }
        .task(id: ref) { await load() }
    }

    /// Sender first: one row opens the details, and the subject sits right above
    /// the email. With no navigation title the Duo reserves no title band, so
    /// this row takes its place.
    private func messageHeader(_ message: MailMessage) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            senderRow(message)
            if details { senderDetails(message) }
            Text(message.subject).font(.title3.weight(.semibold)).textSelection(.enabled)
                .accessibilityAddTraits(.isHeader).accessibilityIdentifier("readerSubject")
            if let error { Label(error, systemImage: "wifi.exclamationmark").font(.footnote).foregroundStyle(.secondary) }
        }.padding(.horizontal, 20)
    }
    private func senderRow(_ message: MailMessage) -> some View {
        let auth = message.imagePolicy?.authentication
        let failed = auth?.status == "failed"
        let date = message.timestamp?.formatted(.dateTime.month(.abbreviated).day().hour().minute())
        let threadCount = (message.thread ?? []).isEmpty ? nil : (message.thread ?? []).count + 1
        let large = typeSize.isAccessibilitySize
        return Button { details.toggle() } label: {
            HStack(alignment: .top, spacing: 10) {
                SenderInitial(name: message.sender, size: 36)
                VStack(alignment: .leading, spacing: 2) {
                    HStack(alignment: .firstTextBaseline, spacing: 4) {
                        Text(message.sender).font(.subheadline.weight(.semibold)).lineLimit(large ? 2 : 1)
                        if let auth {
                            Image(systemName: auth.symbol).font(.caption).foregroundStyle(failed ? Color.red : Color.secondary)
                        }
                        if !large {
                            Spacer(minLength: 8)
                            if let date { dateLabel(date).layoutPriority(1) }
                        }
                    }
                    if large, let date { dateLabel(date) }
                    HStack(spacing: 4) {
                        Text("To " + recipientSummary(message)).lineLimit(1)
                        Image(systemName: details ? "chevron.up" : "chevron.down").font(.caption2)
                        if let threadCount {
                            Spacer(minLength: 8)
                            // Holds the space for the real button laid over it.
                            conversationLabel(threadCount).hidden().anchorPreference(key: ConversationSlot.self, value: .bounds) { $0 }
                        }
                    }.font(.caption).foregroundStyle(.secondary)
                    if failed, let auth { Text(auth.label).font(.caption.weight(.semibold)) }
                }.frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(minHeight: 44).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel([message.sender, auth?.label, date, "To " + recipientSummary(message)].compactMap { $0 }.joined(separator: ", "))
        .accessibilityValue(details ? "Expanded" : "Collapsed")
        .accessibilityHint("Shows sender and recipient details")
        .accessibilityIdentifier("senderDetails")
        .overlayPreferenceValue(ConversationSlot.self) { slot in
            if let threadCount, let slot {
                GeometryReader { proxy in
                    Button { showThread = true } label: {
                        conversationLabel(threadCount).frame(minWidth: 44, minHeight: 44).contentShape(Rectangle())
                    }
                    .accessibilityLabel("\(threadCount) messages in conversation").accessibilityIdentifier("showConversation")
                    .position(x: proxy[slot].midX, y: proxy[slot].midY)
                }
            }
        }
    }
    private func dateLabel(_ date: String) -> some View {
        Text(date).font(.caption2).foregroundStyle(.secondary).monospacedDigit().lineLimit(1)
    }
    private func conversationLabel(_ count: Int) -> some View {
        Label("\(count)", systemImage: "text.bubble").font(.caption)
    }
    private func senderDetails(_ message: MailMessage) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            if let auth = message.imagePolicy?.authentication {
                VStack(alignment: .leading, spacing: 4) {
                    Text(auth.label + (auth.domain.map { ": " + $0 } ?? "")).font(.caption.weight(.medium))
                    Text(auth.explanation).font(.caption).foregroundStyle(.secondary)
                }
            }
            AddressLine(title: "From", addresses: [.init(name: message.fromName, email: message.fromEmail ?? "")])
            AddressLine(title: "To", addresses: message.to ?? [])
            AddressLine(title: "Cc", addresses: message.cc ?? [])
        }.padding(.leading, typeSize.isAccessibilitySize ? 0 : 46).padding(.bottom, 4)
    }
    private func recipientSummary(_ message: MailMessage) -> String {
        let recipients = message.to ?? []
        if recipients.count == 1, recipients[0].email.caseInsensitiveCompare(message.accountEmail ?? "") == .orderedSame { return "me" }
        return recipients.isEmpty ? message.accountEmail ?? "you" : recipients.map(\.display).joined(separator: ", ")
    }
    private func bodyFailure(_ reason: String) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Label("Message couldn’t load", systemImage: "arrow.clockwise.circle").font(.headline)
            Text(reason).font(.subheadline).foregroundStyle(.secondary)
            Button("Try again") { Task { await load() } }.buttonStyle(.bordered).accessibilityIdentifier("retryBody")
        }.padding(20).frame(maxWidth: .infinity, alignment: .leading)
    }
    private func actionBar(_ message: MailMessage) -> some View {
        HStack(spacing: 0) {
            Button { Task { if await store.action("archive", message) { dismiss() } } } label: {
                Label("Archive", systemImage: "archivebox").frame(maxWidth: .infinity, minHeight: 44)
            }.accessibilityIdentifier("readerArchive")
            Button {
                Task { if await store.action(message.starred ? "unstar" : "star", message) { self.message?.starred.toggle() } }
            } label: {
                Label(message.starred ? "Unstar" : "Star", systemImage: message.starred ? "star.fill" : "star").frame(maxWidth: .infinity, minHeight: 44)
            }.accessibilityIdentifier("readerStar")
            Button { store.chatSeed = ref; store.chatPresented = true } label: {
                Label("Ask in Chat", systemImage: "bubble.left.and.bubble.right").frame(maxWidth: .infinity, minHeight: 44)
            }.accessibilityIdentifier("readerChat")
            Button { store.newDraft(reply: message) } label: {
                Label(store.matchingReply(to: ref) == nil ? "Reply" : "Resume reply", systemImage: "arrowshape.turn.up.left").frame(maxWidth: .infinity, minHeight: 44)
            }.accessibilityIdentifier("readerReply")
            Menu {
                Button("Reply all", systemImage: "arrowshape.turn.up.left.2") { store.newDraft(reply: message, all: true) }
                Button(message.read ? "Mark unread" : "Mark read", systemImage: "envelope.badge") { Task { if await store.action(message.read ? "unread" : "read", message) { self.message?.read.toggle() } } }
                Button("Move to…", systemImage: "folder") { move = true }
                Button("Open in Session", systemImage: "arrow.up.forward.app") { store.requestSession(for: ref) }
                Button("Copy ID", systemImage: "number") { Task { await store.copyID(of: ref) } }
                Button("Move to Trash", systemImage: "trash", role: .destructive) { trash = true }
            } label: { Image(systemName: "ellipsis").frame(maxWidth: .infinity, minHeight: 44) }.accessibilityLabel("Message actions")
        }.buttonStyle(.plain).labelStyle(.iconOnly).font(.title3).foregroundStyle(Color.accentColor).padding(.horizontal, 8).padding(.vertical, 4)
            .mailGlass(capsule: true).padding(.horizontal, 12).padding(.vertical, 8)
    }
    private func load() async {
        let requestRef = ref
        imageGeneration += 1; let generation = imageGeneration
        message = store.snapshot.messages[requestRef.id]; html = store.snapshot.html[requestRef.id]
        images = false; error = nil; loading = true; webLoading = true
        defer { if generation == imageGeneration { loading = false } }
        do {
            let loaded = try await store.message(requestRef)
            guard ref == requestRef, generation == imageGeneration, !Task.isCancelled else { return }
            message = loaded
            if loaded.hasHtml == true {
                let allow = loaded.permitsAutomaticImages
                let body = try await store.imageDocument(requestRef, images: allow, automatic: allow)
                guard ref == requestRef, generation == imageGeneration, !Task.isCancelled else { return }
                html = body.html; images = body.imagesAllowed
            }
            guard ref == requestRef, generation == imageGeneration, !Task.isCancelled else { return }
            if !loaded.read, await store.action("read", loaded) { message?.read = true }
            if !store.api.fixture {
                if let status: AgentModeMessageStatus = try? await store.api.get(
                    "/api/agent-mode/message",
                    query: [
                        URLQueryItem(name: "account", value: requestRef.account),
                        URLQueryItem(name: "folder", value: requestRef.folder),
                        URLQueryItem(name: "uid", value: String(requestRef.uid)),
                    ]
                ), ref == requestRef, generation == imageGeneration {
                    agentRun = status.run
                }
            }
        } catch { if ref == requestRef, generation == imageGeneration, !Task.isCancelled { self.error = store.friendly(error) } }
    }
    private func loadImages() async {
        let requestRef = ref
        imageGeneration += 1; let generation = imageGeneration
        defer { if generation == imageGeneration { loading = false } }
        do {
            let body = try await store.imageDocument(requestRef, images: true)
            guard ref == requestRef, generation == imageGeneration, !Task.isCancelled else { return }
            html = body.html; images = body.imagesAllowed
        } catch { if ref == requestRef, generation == imageGeneration { self.error = store.friendly(error) } }
    }
    private func setImageTrust(_ trusted: Bool) async {
        let requestRef = ref
        imageGeneration += 1; let generation = imageGeneration
        updatingImageTrust = true
        images = false // Revocation takes effect before its network response.
        defer { updatingImageTrust = false; if generation == imageGeneration { loading = false } }
        do {
            var payload = requestRef.payload; payload["trusted"] = trusted
            let policy: ImagePolicy = try await store.api.post("/api/image-trust", body: payload)
            guard ref == requestRef, generation == imageGeneration, !Task.isCancelled else { return }
            message?.imagePolicy = policy
            let allow = message?.permitsAutomaticImages == true
            let body = try await store.imageDocument(requestRef, images: allow, automatic: allow)
            guard ref == requestRef, generation == imageGeneration, !Task.isCancelled else { return }
            html = body.html; images = body.imagesAllowed
        } catch { if ref == requestRef, generation == imageGeneration { self.error = store.friendly(error) } }
    }
}

/// Where the sender row leaves room for the conversation button.
private struct ConversationSlot: PreferenceKey {
    static let defaultValue: Anchor<CGRect>? = nil
    static func reduce(value: inout Anchor<CGRect>?, nextValue: () -> Anchor<CGRect>?) { value = value ?? nextValue() }
}

/// The sender's initial, shared by the reader and the press-and-hold preview.
struct SenderInitial: View {
    let name: String
    let size: CGFloat
    var body: some View {
        Text(String(name.prefix(1)).uppercased())
            .font(.headline).foregroundStyle(.white).dynamicTypeSize(...DynamicTypeSize.xxxLarge)
            .frame(width: size, height: size).background(Color.accentColor.opacity(0.8), in: Circle())
            .accessibilityHidden(true)
    }
}

struct AddressLine: View {
    let title: String
    let addresses: [MailAddress]
    var body: some View {
        if !addresses.isEmpty {
            VStack(alignment: .leading, spacing: 4) {
                Text(title).font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                ForEach(Array(addresses.enumerated()), id: \.offset) { _, address in
                    Text(address.name.map { "\($0) <\(address.email)>" } ?? address.email).font(.subheadline).textSelection(.enabled)
                }
            }.frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

struct MailActions: View {
    let store: MailStore
    let message: MailMessage
    var body: some View {
        if message.draft == true { Button("Review before sending", systemImage: "paperplane") { store.review = message.ref } }
        else {
            Button("Reply", systemImage: "arrowshape.turn.up.left") { Task { await reply(false) } }
            Button("Reply all", systemImage: "arrowshape.turn.up.left.2") { Task { await reply(true) } }
            Button("Ask in Chat", systemImage: "bubble.left.and.bubble.right") { store.chatSeed = message.ref; store.chatPresented = true }
            Button("Open in Session", systemImage: "arrow.up.forward.app") {
                store.requestSession(for: message.ref)
            }
            Button("Copy ID", systemImage: "number") { Task { await store.copyID(of: message.ref) } }
            Button("Run Agent Mode", systemImage: "sparkles") {
                Task { await store.runAgentMode(for: message.ref) }
            }
            Button("Archive", systemImage: "archivebox") { Task { await store.action("archive", message) } }
            Button(message.starred ? "Unstar" : "Star", systemImage: "star") { Task { await store.action(message.starred ? "unstar" : "star", message) } }
            Button(message.read ? "Mark unread" : "Mark read", systemImage: "envelope.badge") { Task { await store.action(message.read ? "unread" : "read", message) } }
            if message.notify == true {
                Button("Stop Notifying", systemImage: "bell.slash") { Task { await store.setNotify(message, false) } }
            } else {
                Button("Notify Me", systemImage: "bell") { Task { await store.setNotify(message, true) } }
            }
        }
    }
    private func reply(_ all: Bool) async {
        do { store.newDraft(reply: try await store.message(message.ref), all: all) }
        catch { store.error = store.friendly(error) }
    }
}

/// The long-press preview, as in iOS Mail: the message itself above the actions.
/// It loads the way the reader does (cached first, remote images off) and never
/// marks the message read.
struct MessagePreview: View {
    let store: MailStore
    let message: MailMessage
    @State private var detail: MailMessage?
    @State private var html: String?
    @State private var height: CGFloat = 400
    /// Unobserved, so filling it never redraws anything. Bounded by trimming.
    @MainActor private static var loaded: [String: (MailMessage, String?)] = [:]

    var body: some View {
        let shown = detail ?? message
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 10) {
                HStack(alignment: .top, spacing: 10) {
                    SenderInitial(name: shown.sender, size: 40)
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(alignment: .firstTextBaseline) {
                            Text(shown.sender).font(.headline).lineLimit(1)
                            Spacer(minLength: 8)
                            if let date = shown.timestamp {
                                Text(ChatTime.label(date)).font(.subheadline).foregroundStyle(.secondary)
                            }
                        }
                        let to = shown.to?.map(\.display).joined(separator: ", ")
                            ?? shown.recipients?.joined(separator: ", ") ?? ""
                        if !to.isEmpty { Text("To: " + to).font(.subheadline).foregroundStyle(.secondary).lineLimit(1) }
                    }
                }
                Text(shown.subject).font(.title3.weight(.semibold)).lineLimit(3)
            }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color.mailSurface)
            Divider()
            Group {
                if let html {
                    EmailHTMLView(html: html, height: $height).frame(height: max(height, 400), alignment: .top)
                } else if let text = shown.plainText, !text.isEmpty {
                    Text(text).font(.body).padding(16)
                } else {
                    Text(shown.snippet.isEmpty ? "Loading…" : shown.snippet).font(.body).foregroundStyle(.secondary).padding(16)
                }
            }
            .frame(maxWidth: .infinity, alignment: .topLeading)
        }
        .frame(width: 360, height: 520, alignment: .top)
        .background(Color.mailCanvas)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("messagePreview")
        .task {
            // Read-only: never write the shared cache from here. A cache write
            // redraws the inbox, which rebuilds every row's preview and loads
            // again, so the app never settles (seen in the wide split layout).
            if message.draft == true { return }
            if let (cached, body) = Self.loaded[message.id] { detail = cached; html = body; return }
            html = store.snapshot.html[message.id]
            if let cached = store.snapshot.messages[message.id] { detail = cached }
            guard html == nil else { return }
            do {
                // policy=0: the preview never loads images, so the mini skips
                // the sender check (a helper process) for it.
                let fetched: MailMessage = try await store.api.get("/api/message", query: message.ref.query + [.init(name: "policy", value: "0")])
                detail = fetched
                if fetched.hasHtml == true { html = try await store.api.imageDocument(query: message.ref.query).html }
                if Self.loaded.count > 40 { Self.loaded.removeAll() }
                Self.loaded[message.id] = (fetched, html)
            } catch { }
        }
    }
}

struct MoveView: View {
    let store: MailStore
    let message: MailMessage
    @State private var folders: [MailFolder] = []
    @State private var error: String?
    @State private var busy = false
    @Environment(\.dismiss) private var dismiss
    var body: some View {
        NavigationStack {
            List {
                if let error { Text(error).foregroundStyle(.red) }
                if folders.isEmpty && error == nil { ProgressView("Loading folders…") }
                ForEach(folders.filter { $0.name != message.folder && $0.type != "drafts" }) { folder in
                    Button(folder.label, systemImage: "folder") {
                        busy = true
                        Task { if await store.action("move", message, folder: folder.name) { dismiss() }; busy = false }
                    }.disabled(busy)
                }
            }
            .navigationTitle("Move message").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
            .task {
                do { folders = try await store.api.get("/api/folders", query: [.init(name: "account", value: message.account)]) }
                catch { self.error = store.friendly(error) }
            }
        }.presentationDetents([.medium, .large])
    }
}
