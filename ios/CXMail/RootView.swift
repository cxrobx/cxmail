import SwiftUI

struct RootView: View {
    @Bindable var store: MailStore
    @State private var settings = false
    @State private var chat: ChatStore
    @State private var planLink: CampaignPlanLink?
    @State private var pendingPlan: CampaignPlanLink?
    @State private var campaigns: CampaignsStore
    @State private var proposals: SendProposalsStore
    /// A quick action's email, kept across the tab switch that otherwise clears the selection.
    @State private var quickActionSelection: MessageRef?
    @Environment(\.scenePhase) private var phase

    init(store: MailStore) {
        self.store = store
        _chat = State(initialValue: ChatStore(api: store.api))
        _campaigns = State(initialValue: CampaignsStore(api: store.api))
        _proposals = State(initialValue: SendProposalsStore(api: store.api))
    }
    var body: some View {
        TabView(selection: $store.tab) {
            ForEach(MailTab.allCases) { tab in
                Tab(tab.title, systemImage: tab.symbol, value: tab) {
                    MailWorkspace(store: store, chat: chat, tab: tab, settings: $settings)
                }
                // Agent-proposed sends waiting for a person (Drafts → clock).
                .badge(tab == .drafts ? proposals.pendingCount : 0)
            }
        }
        .tint(Color.accentColor)
        .mailAppearance()
        .environment(campaigns)
        .environment(proposals)
        .safeAreaInset(edge: .bottom, spacing: 0) {
            if !store.deferredActions.isEmpty || store.mutationFeedback != nil || store.copiedID != nil || store.needsUndo != nil {
                MailActionFeedback(store: store)
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            if let pendingPlan {
                HStack {
                    Button("Review proposed copy") { openPlan(pendingPlan) }
                    Spacer()
                    Button("Dismiss") { self.pendingPlan = nil }
                }.padding().background(.regularMaterial)
            }
            if store.pendingDraftLink != nil {
                VStack(alignment: .leading, spacing: 8) {
                    if store.resolvingDraftLink { LinkProgress(noun: "draft") { store.dismissDraftLink() } }
                    else {
                        Text(store.draftLinkError ?? "A linked draft is ready to open.").font(.subheadline)
                        HStack {
                            Button("Try again") { Task { await store.resolvePendingDraftLink() } }.accessibilityIdentifier("retryDraftLink")
                            Button("Dismiss") { store.dismissDraftLink() }.accessibilityIdentifier("dismissDraftLink")
                        }.buttonStyle(.borderless)
                    }
                }.padding().frame(maxWidth: .infinity, alignment: .leading).background(.regularMaterial)
            }
            if store.pendingMessageLink != nil {
                VStack(alignment: .leading, spacing: 8) {
                    if store.resolvingMessageLink { LinkProgress(noun: "email") { store.dismissMessageLink() } }
                    else {
                        Text(store.messageLinkError ?? "A linked email is ready to open.").font(.subheadline)
                        HStack {
                            Button("Try again") { Task { await store.resolvePendingMessageLink() } }.accessibilityIdentifier("retryMessageLink")
                            Button("Dismiss") { store.dismissMessageLink() }.accessibilityIdentifier("dismissMessageLink")
                        }.buttonStyle(.borderless)
                    }
                }.padding().frame(maxWidth: .infinity, alignment: .leading).background(.regularMaterial)
            }
        }
        .task {
            #if DEBUG
            let args = ProcessInfo.processInfo.arguments
            if store.api.fixture, let index = args.firstIndex(of: "--draft-link"), args.indices.contains(index + 1), let url = URL(string: args[index + 1]) {
                store.receiveDraftLink(url)
            }
            // UI tests stand in for pressing and holding a mail alert.
            if store.api.fixture {
                let ref = MessageRef(account: "work", folder: "INBOX", uid: 10)
                if args.contains("--notification-reply") { PushNotifications.shared.pendingAction = .reply(ref) }
                if args.contains("--notification-proposed-reply") { PushNotifications.shared.pendingAction = .proposedReply(ref) }
                // ...for tapping an expired campaign's alert.
                if args.contains("--notification-campaign") {
                    PushNotifications.shared.pendingAction = PushNotifications.campaignAction(
                        identifier: UNNotificationDefaultActionIdentifier,
                        userInfo: ["campaign_id": Fixtures.expiredCampaign])
                }
                // ...and for pressing and holding the app icon.
                if args.contains("--quick-action-message") { QuickActionRouter.shared.pending = .message(ref) }
                if args.contains("--quick-action-needs-you") { QuickActionRouter.shared.pending = .needsYou }
            }
            // Deep-link a fixture launch without the system "Open in" prompt.
            if store.api.fixture, let index = args.firstIndex(of: "--open-url"), args.indices.contains(index + 1),
               let url = URL(string: args[index + 1]) { openURL(url) }
            #endif
        }
        .task { await PushNotifications.shared.connect(store.api) }
        .task { await campaigns.refreshBadge() }
        .task { await proposals.refreshBadge() }
        .onChange(of: phase) { _, value in if value == .active { Task { await proposals.refreshBadge() } } }
        .onChange(of: PushNotifications.shared.pendingAction, initial: true) { _, action in
            if let action { perform(action) }
        }
        .onChange(of: QuickActionRouter.shared.pending, initial: true) { _, route in
            if let route { performQuickAction(route) }
        }
        .task { await MailQuickActions.refresh(store.api) }
        .task(id: store.listKey) {
            if store.tab == .search { try? await Task.sleep(for: .milliseconds(300)); if Task.isCancelled { return } }
            await store.load()
        }
        .task(id: phase == .active && store.tab == .drafts) {
            guard phase == .active, store.tab == .drafts else { return }
            while !Task.isCancelled {
                do { try await Task.sleep(for: .seconds(30)) } catch { return }
                guard !Task.isCancelled, store.tab == .drafts else { return }
                if !store.loading && store.review == nil && store.composer == nil && !store.rows.isEmpty {
                    await store.load()
                }
            }
        }
        .onChange(of: phase) { _, value in
            if value == .active { Task { await store.load(); await PushNotifications.shared.connect(store.api); await campaigns.refreshBadge(); await MailQuickActions.refresh(store.api) }; if store.chatPresented || store.chatDocked { chat.resume() } }
            else { chat.pause(); if let draft = store.composer { store.remember(draft) } }
        }
        .onChange(of: store.tab) { _, _ in
            store.selected = quickActionSelection
            quickActionSelection = nil
        }
        .onChange(of: store.chatPresented) { _, showing in if showing { store.chatDocked = false } }
        .sheet(item: $planLink, onDismiss: { Task { await campaigns.refreshBadge() } }) { link in
            CampaignLinkSheet(store: campaigns, id: link.campaignID)
                .id(link.id)
                .interactiveDismissDisabled(campaigns.mutating)
                .mailAppearance()
        }
        .sheet(isPresented: $settings) { SettingsView(store: store) }
        .sheet(isPresented: $store.showNeedsSettings) {
            NavigationStack {
                NeedsSettings(store: store)
                    .toolbar {
                        ToolbarItem(placement: .confirmationAction) {
                            Button("Done") { store.showNeedsSettings = false }
                        }
                    }
            }
        }
        .sheet(isPresented: $proposals.presented, onDismiss: { Task { await proposals.refreshBadge() } }) {
            ScheduledSendsView(store: store).environment(proposals)
        }
        .sheet(isPresented: $campaigns.presented, onDismiss: { Task { await campaigns.refreshBadge() } }) {
            CampaignsSheet(store: campaigns).presentationSizing(.page)
        }
        .sheet(item: $store.composer) { draft in ComposerView(store: store, initial: draft) }
        .sheet(item: $store.review, onDismiss: { store.clearLinkedReview() }) { ref in
            ReviewView(store: store, ref: ref, initialDraftId: store.linkedDraftId)
        }
        .sheet(isPresented: $store.chatPresented, onDismiss: { if !store.chatDocked { chat.pause() } }) {
            ChatView(mail: store, chat: chat, docked: false, canDock: store.chatCanDock,
                onPresentationChange: { store.chatDocked = true; store.chatPresented = false },
                onClose: { store.chatPresented = false })
        }
        .task(id: store.draftLinkRequest) { await store.resolvePendingDraftLink() }
        .task(id: store.messageLinkRequest) { await store.resolvePendingMessageLink() }
        .onChange(of: store.linkedMessage) { _, ref in if let ref { showLinkedMessage(ref) } }
        .onContinueUserActivity(NSUserActivityTypeBrowsingWeb) { activity in
            if let url = activity.webpageURL, url.scheme == "https" { openURL(url) }
        }
        .onOpenURL(perform: openURL)
        .alert("CX Mail", isPresented: Binding(get: { store.notice != nil }, set: { if !$0 { store.notice = nil } })) {
            Button("OK", role: .cancel) { store.notice = nil }
        } message: { Text(store.notice ?? "") }
        .alert("Open in Session", isPresented: Binding(
            get: { store.sessionPromptRef != nil }, set: { if !$0 { store.sessionPromptRef = nil } }),
            presenting: store.sessionPromptRef) { ref in
            TextField("Message to T3 (optional)", text: $store.sessionPrompt)
            Button("Cancel", role: .cancel) {}
            Button("Open Session") {
                let prompt = store.sessionPrompt
                Task { await store.openSession(for: ref, prompt: prompt) }
            }
            .disabled(store.sessionPrompt.unicodeScalars.count > 4_000)
        } message: { _ in
            Text("Start a T3 session for this email.")
        }
    }

    private func openPlan(_ link: CampaignPlanLink) {
        guard store.composer == nil, store.review == nil, !store.chatPresented,
              !settings, !proposals.presented, !campaigns.presented, !store.resolvingDraftLink, !store.resolvingMessageLink,
              store.sessionPromptRef == nil else {
            pendingPlan = link
            return
        }
        pendingPlan = nil
        planLink = link
    }

    /// A tapped alert or one of its press-and-hold actions.
    private func perform(_ action: MailNotificationAction) {
        PushNotifications.shared.pendingAction = nil
        switch action {
        case .read(let ref): store.selected = ref
        case .reply(let ref): Task { await store.replyFromNotification(ref, proposed: false) }
        case .proposedReply(let ref): Task { await store.replyFromNotification(ref, proposed: true) }
        case .openSession(let ref): store.requestSession(for: ref)
        case .agentReady(let ref, let draftId, _):
            // The session opens only from its own button, never from a tap.
            store.selected = ref
            if let draftId { store.openDraft(id: draftId) }
        case .agentNeedsInput(let ref, let sessionURL):
            store.selected = ref
            if let sessionURL {
                Task { await store.openValidatedSessionURL(sessionURL) }
            }
        case .openAgentSession(let sessionURL):
            Task { await store.openValidatedSessionURL(sessionURL) }
        case .reviewAgentDraft(let draftId):
            store.openDraft(id: draftId)
        case .openCampaign(let id):
            // The same route as the campaign's https link.
            guard !campaigns.mutating else { return }
            store.showNeedsSettings = false
            openPlan(CampaignPlanLink(campaignID: id))
        }
    }

    /// A Home Screen quick action: one Needs You email, or the whole queue, across all accounts.
    /// Browsing sheets close so the result is visible; a composer or draft review stays open.
    private func performQuickAction(_ route: MailQuickActions.Route) {
        QuickActionRouter.shared.pending = nil
        store.showNeedsSettings = false
        settings = false
        planLink = nil
        store.chatPresented = false
        if !campaigns.mutating { campaigns.presented = false }
        if !proposals.mutating { proposals.presented = false }
        store.scope = ""
        store.needsLane = .needsResponse
        switch route {
        case .message(let ref):
            // Drafts would open the email in the draft review; read it from Needs You instead.
            if store.tab != .needsYou { quickActionSelection = ref; store.tab = .needsYou }
            store.selected = ref
        case .needsYou:
            store.tab = .needsYou
            store.selected = nil
        }
    }

    /// The email a link resolved to, in the current tab's reader. The Drafts tab
    /// opens its selection for sending, so the email shows in the Inbox instead.
    private func showLinkedMessage(_ ref: MessageRef) {
        store.linkedMessage = nil
        if store.tab == .drafts { quickActionSelection = ref; store.tab = .inbox }
        store.selected = ref
    }

    private func openURL(_ url: URL) {
        guard !campaigns.mutating else { return }
        store.showNeedsSettings = false
        if let link = CampaignPlanLink.parse(url) { openPlan(link); return }
        if DraftLink.parse(url) != nil {
            planLink = nil
            settings = false
            store.receiveDraftLink(url)
            return
        }
        if let link = MessageLink.parse(url) {
            planLink = nil
            settings = false
            if !proposals.mutating { proposals.presented = false }
            campaigns.presented = false
            store.receiveMessageLink(link)
            return
        }
        guard url.scheme == "cxmail" else { return }
        if let path = CampaignRoute.path(from: url) { settings = false; campaigns.open(path); return }
        if let id = SendProposalLink.id(from: url) { settings = false; proposals.open(id); return }
        if url.host == "compose" { store.newDraft() }
        if url.host == "unread" {
            store.category = "unread"; store.tab = .inbox; store.selected = nil
        } else if let tab = MailTab(rawValue: url.host ?? "") { store.tab = tab }
    }

}

struct MailWorkspace: View {
    @Bindable var store: MailStore
    let chat: ChatStore
    let tab: MailTab
    @Binding var settings: Bool
    @State private var columns: NavigationSplitViewVisibility = .detailOnly
    @AppStorage(DuoLayout.inboxFractionStorageKey) private var inboxFraction = 0.0
    @GestureState private var dividerTranslation: CGFloat = 0
    @FocusState private var searchFocused: Bool
    @State private var keyboardVisible = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(CampaignsStore.self) private var campaigns

    var body: some View {
        GeometryReader { geometry in
            let layout = geometry.mailLayout
            let width = geometry.size.width
            let inboxWidth = layout.inboxWidth(total: width, fraction: inboxFraction, offset: dividerTranslation)
            Group {
                if store.chatDocked && store.tab == tab {
                    DockedChatWorkspace(store: store, chat: chat) {
                        if let ref = store.selected {
                            destination(ref)
                                .toolbar { ToolbarItem(placement: .topBarLeading) {
                                    Button(tab.title, systemImage: tab.symbol) { store.selected = nil }.accessibilityIdentifier("dockInbox")
                                } }
                        } else { MailboxView(store: store, tab: tab, split: true, settings: $settings, searchFocused: $searchFocused, keyboardVisible: keyboardVisible, actionsVisible: actionsVisible) }
                    }
                } else if layout.split || layout.overlay {
                    NavigationSplitView(columnVisibility: columnBinding) {
                        MailboxView(store: store, tab: tab, split: true, settings: $settings, searchFocused: $searchFocused, keyboardVisible: keyboardVisible, largeTitle: layout.overlay,
                                    actionsVisible: actionsVisible, showsActions: layout.overlay)
                            .padding(.trailing, max(0, layout.gap - 1))
                            .toolbar(removing: .sidebarToggle)
                            .toolbar {
                                if layout.overlay && hasSelection {
                                    ToolbarItem(placement: .topBarLeading) {
                                        Button("Hide \(tab.title)", systemImage: "sidebar.left") { setColumns(.detailOnly) }
                                            .accessibilityIdentifier("hideInbox")
                                    }
                                }
                            }
                            .navigationSplitViewColumnWidth(min: inboxWidth + layout.gap - 1,
                                ideal: inboxWidth + layout.gap - 1, max: inboxWidth + layout.gap - 1)
                    } detail: {
                        NavigationStack {
                            Group {
                                if store.tab == tab, let ref = store.selected { destination(ref, split: true) }
                                else { ContentUnavailableView("Choose a message", systemImage: "envelope.open", description: Text(layout.overlay ? "Open \(tab.title) to choose a message." : "Your conversation will open here.")) }
                            }
                            .toolbar {
                                SearchKeyboardToolbar(enabled: tab == .search, focused: $searchFocused)
                                if !layout.overlay { MailboxActions(store: store, visible: actionsVisible) }
                                if layout.overlay || columns == .detailOnly {
                                    ToolbarItem(placement: .topBarLeading) {
                                        Button("Show \(tab.title)", systemImage: "sidebar.left") { setColumns(.all) }
                                            .accessibilityIdentifier("showInbox")
                                    }
                                }
                            }
                        }
                        .accessibilityElement(children: .contain)
                        .accessibilityIdentifier("detailPane")
                        .navigationSplitViewColumnWidth(min: 300, ideal: 300, max: .infinity)
                    }
                    .modifier(MailSplitStyle(overlay: layout.overlay))
                    // Wide Duo geometry can arrive before its size-class update.
                    .environment(\.horizontalSizeClass, .regular)
                    .overlay(alignment: .leading) {
                        if layout.adjustable && columns != .detailOnly {
                            splitDivider(layout: layout, width: width, inboxWidth: inboxWidth)
                        }
                    }
                } else {
                    NavigationStack {
                        MailboxView(store: store, tab: tab, split: false, settings: $settings, searchFocused: $searchFocused, keyboardVisible: keyboardVisible, actionsVisible: actionsVisible)
                            .toolbar { SearchKeyboardToolbar(enabled: tab == .search, focused: $searchFocused) }
                            .navigationDestination(isPresented: Binding(get: { store.tab == tab && store.selected != nil }, set: { if !$0 { store.selected = nil } })) {
                                if let ref = store.selected { destination(ref) }
                            }
                    }
                }
            }
            .onChange(of: layout, initial: true) { _, new in
                columns = new.overlay && hasSelection ? .detailOnly : .all
            }
            .onChange(of: geometry.size.width >= 640, initial: true) { _, value in updateDockAvailability(value) }
            .onChange(of: store.tab) { _, _ in updateDockAvailability(geometry.size.width >= 640) }
            .onChange(of: store.selected) { _, ref in
                // With nothing selected the inbox stays open; a blank
                // "Choose a message" pane reads as a broken tab.
                if layout.overlay { setColumns(ref != nil && store.tab == tab ? .detailOnly : .all) }
                else if ref == nil { setColumns(.all) }
            }
        }
        // Choose navigation from the window, not keyboard-reduced space.
        // Otherwise a wide Duo drops below 500pt, destroys the focused search
        // navigator, dismisses its keyboard and immediately becomes wide again.
        .ignoresSafeArea(.keyboard, edges: tab == .search && !store.chatDocked ? .bottom : [])
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillShowNotification)) { _ in keyboardVisible = true }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillHideNotification)) { _ in keyboardVisible = false }
    }
    private func splitDivider(layout: DuoLayout, width: CGFloat, inboxWidth: CGFloat) -> some View {
        Capsule()
            .fill(.secondary)
            .frame(width: 4, height: 44)
            .frame(width: 24, height: 56)
            .contentShape(Rectangle())
            .offset(x: inboxWidth - 12)
            .gesture(DragGesture(minimumDistance: 2, coordinateSpace: .global)
                .updating($dividerTranslation) { value, translation, _ in translation = value.translation.width }
                .onEnded { value in
                    inboxFraction = layout.inboxWidth(total: width, fraction: inboxFraction, offset: value.translation.width) / width
                })
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("Mailbox and reader divider")
            .accessibilityValue("\(Int(inboxWidth / width * 100)) percent mailbox")
            .accessibilityAdjustableAction { direction in
                switch direction {
                case .increment: inboxFraction = layout.inboxWidth(total: width, fraction: inboxFraction, offset: 24) / width
                case .decrement: inboxFraction = layout.inboxWidth(total: width, fraction: inboxFraction, offset: -24) / width
                @unknown default: break
                }
            }
            .accessibilityIdentifier("mailSplitDivider")
    }
    private var actionsVisible: Bool {
        !keyboardVisible && store.composer == nil && store.review == nil && !store.chatPresented && !settings && !campaigns.presented
    }
    private var hasSelection: Bool { store.tab == tab && store.selected != nil }
    /// The drawer can only close once a message is open; a dismissal tap or
    /// swipe with nothing selected reopens it so the inbox stays on screen.
    private var columnBinding: Binding<NavigationSplitViewVisibility> {
        Binding(get: { columns }, set: { value in
            columns = value
            // Accept, then reopen: a refused write leaves the split view
            // holding its own collapsed state with nothing to redraw it.
            if value == .detailOnly && !hasSelection { reopenInbox() }
        })
    }
    private func reopenInbox() {
        Task { @MainActor in if !hasSelection && columns == .detailOnly { setColumns(.all) } }
    }
    private func setColumns(_ value: NavigationSplitViewVisibility) {
        withAnimation(reduceMotion ? nil : .default) { columns = value }
    }
    private func updateDockAvailability(_ value: Bool) {
        guard store.tab == tab else { return }
        store.chatCanDock = value
        if !value && store.chatDocked { store.chatDocked = false; store.chatPresented = true }
    }
    @ViewBuilder func destination(_ ref: MessageRef, split: Bool = false) -> some View {
        if tab == .drafts { ReviewView(store: store, ref: ref, embedded: true) }
        else { ReaderView(store: store, ref: ref, split: split) }
    }
}

private struct MailSplitStyle: ViewModifier {
    let overlay: Bool
    func body(content: Content) -> some View {
        if overlay { content.navigationSplitViewStyle(.prominentDetail) }
        else { content.navigationSplitViewStyle(.balanced) }
    }
}

struct MailboxView: View {
    @Bindable var store: MailStore
    let tab: MailTab
    let split: Bool
    @Binding var settings: Bool
    var searchFocused: FocusState<Bool>.Binding
    var keyboardVisible: Bool
    var largeTitle = false
    var actionsVisible = true
    /// Off when the reader's column carries them instead (see MailboxActions).
    var showsActions = true
    @Environment(CampaignsStore.self) private var campaigns
    @Environment(SendProposalsStore.self) private var proposals
    let categories = ["all", "primary", "unread", "starred", "updates", "promotions", "social"]
    private var visibleRows: [MailMessage] {
        tab == .needsYou ? store.visibleRows.filter { ($0.needsLane ?? .needsResponse) == store.needsLane } : store.visibleRows
    }

    var body: some View {
        List {
            if tab == .drafts, let ref = store.unavailableDraft, store.account.isEmpty || store.account == ref.account {
                Section {
                    HStack(alignment: .top, spacing: 8) {
                        VStack(alignment: .leading, spacing: 8) {
                            Label("Drafts updated", systemImage: "arrow.clockwise").font(.headline)
                            Text(MailError.draftUnavailable.localizedDescription).font(.subheadline).foregroundStyle(.secondary)
                        }.accessibilityElement(children: .combine).accessibilityIdentifier("draftUpdated")
                        Spacer(minLength: 0)
                        Button { store.unavailableDraft = nil } label: {
                            Image(systemName: "xmark").frame(width: 44, height: 44).contentShape(Rectangle())
                        }.buttonStyle(.borderless).accessibilityLabel("Dismiss draft update")
                    }.padding(.vertical, 8)
                }
            }
            if let error = store.mailboxError {
                Section {
                    VStack(alignment: .leading, spacing: 6) {
                        Label(mailboxStatusTitle, systemImage: store.mailboxOffline ? "wifi.slash" : "exclamationmark.circle")
                            .font(.subheadline.weight(.semibold))
                        if let refresh = store.lastMailboxRefresh {
                            Text("Last refreshed \(refresh.formatted(date: .abbreviated, time: .shortened))")
                                .font(.footnote).foregroundStyle(.secondary)
                        }
                        Text(error).font(.subheadline).foregroundStyle(.secondary)
                        Button("Try again") { Task { await store.load() } }.accessibilityIdentifier("retryConnection")
                    }.padding(.vertical, 8)
                }
            }
            if let error = store.error {
                Section {
                    Label(error, systemImage: "exclamationmark.circle")
                        .font(.subheadline).foregroundStyle(.secondary)
                        .padding(.vertical, 8)
                }
            }
            if tab == .drafts, !store.visibleLocalDrafts.isEmpty {
                Section("Drafts on this iPhone") {
                    ForEach(store.visibleLocalDrafts) { draft in
                        resumeRow(draft)
                    }
                }
            } else if tab == .inbox, let latest = store.visibleLocalDrafts.first(where: { $0.revision == nil }) {
                Section { resumeRow(latest) }
            }
            if tab == .search && !(keyboardVisible && searchFocused.wrappedValue) {
                Section { MailSearchFilters(store: store) }
            }
            if tab == .search, !store.query.isEmpty, let status = store.searchStatusText {
                Section {
                    HStack {
                        Text(status).font(.footnote).foregroundStyle(.secondary).accessibilityIdentifier("searchStatus")
                        if store.loading { Spacer(); ProgressView().controlSize(.small) }
                    }
                }
            }
            Section {
                if store.loading && visibleRows.isEmpty {
                    ForEach(0..<5) { _ in MessageRow(message: Self.placeholder, sent: false).redacted(reason: .placeholder).accessibilityHidden(true) }
                } else if visibleRows.isEmpty {
                    ContentUnavailableView(emptyTitle, systemImage: tab.symbol, description: Text(emptyDescription))
                        .listRowBackground(Color.clear)
                } else {
                    ForEach(visibleRows) { message in
                        HStack(alignment: .top, spacing: 0) {
                            Button {
                                store.unavailableDraft = nil
                                if tab == .drafts && !split { store.review = message.ref }
                                else { store.selected = message.ref }
                            } label: { MessageRow(message: message, sent: tab == .sent, accountLabel: accountLabel(for: message), address: store.addressLabel(for: message)) }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier("message-\(message.uid)")
                            .contextMenu { MailActions(store: store, message: message) } preview: { MessagePreview(store: store, message: message) }
                            if tab == .needsYou && message.needsLane == .needsResponse && message.needsMembers?.isEmpty == false {
                                NeedsMenu(store: store, message: message)
                            }
                        }
                        .listRowBackground(store.selected == message.ref && split ? Color.accentColor.opacity(0.14) : Color.clear)
                        .listRowInsets(.init(top: 0, leading: 16, bottom: 0, trailing: 16))
                        .swipeActions(edge: .trailing, allowsFullSwipe: false) {
                            if tab != .drafts {
                                Button("Archive", systemImage: "archivebox") { Task { await store.action("archive", message) } }.tint(.accentColor)
                                Button(message.starred ? "Unstar" : "Star", systemImage: message.starred ? "star.slash" : "star") { Task { await store.action(message.starred ? "unstar" : "star", message) } }.tint(.orange)
                            }
                        }
                        .swipeActions(edge: .leading, allowsFullSwipe: true) {
                            if tab != .drafts {
                                Button(message.read ? "Unread" : "Read", systemImage: message.read ? "envelope.badge" : "envelope.open") { Task { await store.action(message.read ? "unread" : "read", message) } }.tint(.accentColor)
                            }
                        }
                    }
                    if store.hasMore {
                        Button { Task { await store.load(more: true) } } label: { HStack { Spacer(); if store.loadingMore { ProgressView() } else { Text("Load more") }; Spacer() } }
                            .disabled(store.loadingMore)
                    }
                }
            }
        }
        .listStyle(.plain)
        .environment(\.defaultMinListRowHeight, 0)
        .scrollContentBackground(.hidden)
        .background(Color.mailCanvas)
        .navigationTitle(tab.title)
        .navigationBarTitleDisplayMode(split && !largeTitle ? .inline : .large)
        .toolbar {
            if tab == .drafts {
                ToolbarItem(placement: .topBarTrailing) {
                    // The count rides in the title: the Duo's toolbar rail drops accessibilityValue,
                    // and the title is what VoiceOver reads for an icon-only bar button.
                    Button(proposals.pendingCount > 0 ? "Scheduled sends, \(proposals.pendingCount) awaiting your approval" : "Scheduled sends",
                           systemImage: proposals.pendingCount > 0 ? "clock.badge.exclamationmark" : "clock") { proposals.open() }
                        .accessibilityIdentifier("scheduledSends")
                }
            }
            if showsActions { MailboxActions(store: store, visible: actionsVisible) }
        }
        .refreshable { await store.load() }
        .safeAreaInset(edge: .top, spacing: 0) { mailboxControls }
        .modifier(MailSearch(enabled: tab == .search, query: $store.searchText, focused: searchFocused))
        .sensoryFeedback(.selection, trigger: store.category)
        .sensoryFeedback(.selection, trigger: store.selected)
    }
    private var mailboxStatusTitle: String {
        if store.mailboxOffline { return visibleRows.isEmpty ? "Offline" : "Offline · showing saved mail" }
        return "Couldn’t refresh \(tab.title)"
    }
    private var emptyTitle: String {
        if store.mailboxOffline { return "No saved mail for this view" }
        if store.mailboxError != nil { return "Mail unavailable" }
        switch tab {
        case .search: return store.query.isEmpty ? "Search your mail" : "No matching mail"
        case .needsYou: return store.needsLane == .waiting ? "No outstanding replies" : "You’re caught up"
        case .drafts: return "No drafts"
        case .sent: return "No sent mail"
        case .inbox: return "You’re all caught up"
        }
    }
    private var emptyDescription: String {
        if store.mailboxError != nil { return "Try refreshing this view again." }
        switch tab {
        case .search: return store.query.isEmpty ? "Find words, people, or describe what you remember." : "Try different words or choose another account."
        case .needsYou: return store.needsLane == .waiting
            ? "Conversations will appear here while you wait for a response."
            : "Messages asking for a reply, decision, follow-up, or review will appear here."
        case .drafts: return "Drafts saved on the mini will appear here."
        case .sent: return "Messages you send will appear here."
        case .inbox: return "Pull to refresh or choose another mailbox."
        }
    }
    private var mailboxControls: some View {
        VStack(spacing: 0) {
            HStack(spacing: 0) {
                MailAccountTabs(accounts: store.snapshot.accounts, addressGroups: store.addressGroups, selected: store.scope, customNames: store.accountTabNames,
                                expandedFolders: store.expandedAccountFolders, toggleFolder: store.toggleAccountFolder) { scope in
                    store.scope = scope
                    store.selected = nil
                }
                campaignsButton
                Button { settings = true } label: {
                    Image(systemName: "gearshape").frame(width: 44, height: 44).contentShape(Rectangle())
                }.accessibilityLabel("Settings")
            }.padding(.trailing, 4)
            if tab == .inbox {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 6) {
                        ForEach(categories, id: \.self) { category in
                            Button { store.category = category } label: {
                                Text(category.capitalized)
                                    .font(.footnote.weight(store.category == category ? .semibold : .regular))
                                    .padding(.horizontal, 9).padding(.vertical, 5)
                                    .background(store.category == category ? Color.accentColor.opacity(0.12) : .clear, in: Capsule())
                                    .frame(minWidth: 44, minHeight: 44)
                                    .contentShape(Rectangle())
                            }.foregroundStyle(store.category == category ? Color.accentColor : .secondary)
                                .accessibilityAddTraits(store.category == category ? .isSelected : [])
                                .accessibilityIdentifier("inboxFilter-\(category)")
                        }
                    }
                }.contentMargins(.horizontal, 8, for: .scrollContent)
            }
            if tab == .needsYou {
                HStack {
                    Picker("Queue", selection: $store.needsLane) {
                        ForEach(NeedsYouLane.allCases) { lane in Text(lane.title).tag(lane) }
                    }
                    .pickerStyle(.segmented)
                    .accessibilityIdentifier("needsYouLane")
                }
                .frame(minHeight: 44)
                .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 16)
            }
        }
        .buttonStyle(.plain)
        .mailGlass()
        .padding(.horizontal, 12).padding(.top, 4).padding(.bottom, 8)
    }
    /// Campaigns live beside Settings, not as a sixth tab (which would overflow into More).
    private var campaignsButton: some View {
        let count = campaigns.attentionCount
        return Button { campaigns.open() } label: {
            Image(systemName: "megaphone")
                .frame(width: 44, height: 44)
                .contentShape(Rectangle())
                .overlay(alignment: .topTrailing) {
                    if count > 0 {
                        Text(count, format: .number)
                            .font(.caption2.weight(.semibold)).monospacedDigit()
                            .foregroundStyle(.white)
                            .padding(.horizontal, 4)
                            .frame(minWidth: 16, minHeight: 16)
                            .background(Color.red, in: Capsule())
                            .offset(x: -2, y: 4)
                            .accessibilityHidden(true)
                    }
                }
        }
        .accessibilityLabel("Campaigns")
        .accessibilityValue(count > 0 ? "\(count) need\(count == 1 ? "s" : "") attention" : "")
        .accessibilityIdentifier("campaigns")
    }
    private func resumeRow(_ draft: LocalDraft) -> some View {
        let account = store.snapshot.accounts.first { $0.id == draft.account }
        let name = account.map { MailAccountTabs.displayName(for: $0, in: store.snapshot.accounts, customNames: store.accountTabNames) }
        let count = draft.localAttachmentIDs.count + (draft.revision?.attachments.count ?? 0)
        let parts = [name ?? draft.account, draft.to, count == 0 ? "" : count == 1 ? "1 attachment" : "\(count) attachments"]
        return Button {
            guard store.composer == nil else { return }
            store.composer = draft
        } label: {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(draft.subject.isEmpty ? "Untitled message" : draft.subject)
                        .font(.headline).foregroundStyle(.primary).lineLimit(2)
                    Text(parts.filter { !$0.isEmpty }.joined(separator: " · "))
                        .font(.subheadline).foregroundStyle(.secondary).lineLimit(2)
                }
                Spacer(minLength: 0)
                Text("Resume").font(.subheadline.weight(.medium)).foregroundStyle(Color.accentColor)
            }
            .frame(minHeight: 44).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(tab == .drafts ? "recoverDraft-\(draft.id)" : "recoverDraft")
    }

    private func accountLabel(for message: MailMessage) -> String? {
        guard store.scope.isEmpty,
              let account = store.snapshot.accounts.first(where: { $0.id == message.account }) else { return nil }
        return MailAccountTabs.displayName(for: account, in: store.snapshot.accounts, customNames: store.accountTabNames)
    }
    static let placeholder = MailMessage(account: "", folder: "", uid: 0, subject: "A note about next week", fromName: "Your correspondent", date: "", snippet: "A preview of your message will appear here.", read: false, starred: false, attachments: false)
}

/// Chat and compose as bar items, so the Duo puts them in its side rail, clear of the mail.
/// Open wide, only the reader's column reaches the rail, so they belong to its toolbar there.
struct MailboxActions: ToolbarContent {
    let store: MailStore
    var visible: Bool
    var body: some ToolbarContent {
        if visible {
            ToolbarItemGroup(placement: .topBarTrailing) {
                Button("Chat", systemImage: "bubble.left.and.bubble.right") { store.chatPresented = true }
                    .accessibilityIdentifier("openChat")
                Button("Compose", systemImage: "square.and.pencil") { store.newDraft() }
                    .accessibilityIdentifier("compose").keyboardShortcut("n", modifiers: .command)
            }
        }
    }
}

struct SearchKeyboardToolbar: ToolbarContent {
    var enabled: Bool
    var focused: FocusState<Bool>.Binding
    var body: some ToolbarContent {
        if enabled && focused.wrappedValue {
            ToolbarItem(placement: .topBarTrailing) {
                Button("Hide keyboard", systemImage: "keyboard.chevron.compact.down") { focused.wrappedValue = false }
                    .accessibilityIdentifier("hideSearchKeyboard")
            }
        }
    }
}

struct MailSearch: ViewModifier {
    var enabled: Bool
    @Binding var query: String
    var focused: FocusState<Bool>.Binding
    func body(content: Content) -> some View {
        if enabled {
            content
                .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Search mail")
                .searchFocused(focused)
                .searchPresentationToolbarBehavior(.avoidHidingContent)
                .autocorrectionDisabled()
        } else { content }
    }
}

struct MessageRow: View {
    let message: MailMessage
    let sent: Bool
    var accountLabel: String? = nil
    /// Which of your other addresses this was sent to. Says more than the account
    /// it landed in, so it takes that label's place.
    var address: AddressGroup? = nil

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            Circle().fill(message.read ? Color.clear : Color.accentColor).frame(width: 6, height: 6).padding(.top, 6)
            VStack(alignment: .leading, spacing: 3) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(sent ? "To: " + (message.recipients ?? []).joined(separator: ", ") : message.sender)
                        .font(.subheadline.weight(.semibold)).lineLimit(1).frame(maxWidth: .infinity, alignment: .leading)
                    if message.starred { Image(systemName: "star.fill").font(.caption2).foregroundStyle(.orange).accessibilityLabel("Starred") }
                    if message.attachments { Image(systemName: "paperclip").font(.caption2).foregroundStyle(.secondary).accessibilityLabel("Has attachments") }
                    if let address {
                        HStack(spacing: 4) {
                            Circle().fill(address.tint).frame(width: 6, height: 6)
                            Text(address.name).font(.caption2.weight(.semibold)).foregroundStyle(.secondary)
                                .lineLimit(1).truncationMode(.middle)
                        }
                        .frame(maxWidth: 110, alignment: .trailing).fixedSize(horizontal: true, vertical: false)
                        .accessibilityElement(children: .ignore)
                        .accessibilityLabel(sent ? "From \(address.name)" : "To \(address.name)")
                    } else if let accountLabel {
                        Text(accountLabel).font(.caption2.weight(.medium)).foregroundStyle(.secondary)
                            .lineLimit(1).truncationMode(.middle)
                            .frame(maxWidth: 84, alignment: .trailing).fixedSize(horizontal: true, vertical: false)
                            .accessibilityLabel("Account \(accountLabel)")
                    }
                    if let date = message.timestamp { Text(date, format: .dateTime.month(.abbreviated).day()).font(.caption2).foregroundStyle(.secondary).monospacedDigit().fixedSize() }
                }
                Text(message.subject).font(.subheadline.weight(message.read ? .regular : .semibold)).lineLimit(2)
                let preview = message.needsEvidence.flatMap { $0.isEmpty ? nil : $0 } ?? message.snippet
                if !preview.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    Text(preview).font(.footnote).foregroundStyle(.secondary).lineLimit(2)
                }
                if let deadline = message.needsDeadline {
                    Label("Due \(deadline)", systemImage: "calendar")
                        .font(.caption).foregroundStyle(.secondary)
                }
                if let needsActionLabel {
                    Text(needsActionLabel).font(.caption2.weight(.medium)).foregroundStyle(.secondary)
                }
            }
        }
        .foregroundStyle(.primary).padding(.vertical, 12)
        .frame(maxWidth: .infinity, minHeight: 72, alignment: .leading)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityValue(message.read ? "Read" : "Unread")
    }

    private var needsActionLabel: String? {
        switch message.needsAction {
        case "decision": "Decision"
        case "reply": "Reply"
        case "follow_up": "Follow up"
        case "review": "Review"
        case "alert": "Alert"
        default: nil
        }
    }
}
