import SwiftUI

enum SearchDate: String, CaseIterable, Identifiable {
    case any = "Any date"
    case today = "Today"
    case week = "Last 7 days"
    case month = "Last 30 days"

    var id: Self { self }

    var operatorText: String? {
        let days: Int
        switch self {
        case .any: return nil
        case .today: days = 0
        case .week: days = 6
        case .month: days = 29
        }
        guard let start = Calendar.current.date(byAdding: .day, value: -days, to: Date()) else { return nil }
        let format = Date.ISO8601FormatStyle(dateSeparator: .dash, timeZone: .current).year().month().day()
        return "after:\(start.formatted(format))"
    }
}

private struct ScopedMailAnswer: Decodable {
    struct Source: Decodable {
        struct Message: Decodable {
            let accountId: String
            let folderName: String
            let uid: Int
            let subject: String?
        }
        let result: Message
        let source: String
    }
    let text: String
    let sources: [Source]
    let warning: String?
    let uncited: Bool
}

struct MailSearchFilters: View {
    @Bindable var store: MailStore
    @State private var showSender = false
    @State private var senderText = ""
    @State private var answer: ScopedMailAnswer?
    @State private var error: String?
    @State private var request: Task<Void, Never>?

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 16) {
                    filters
                    // Ask Mail reads one account or all of them; it can't be held to one address.
                    if store.addressGroup == nil, !store.searchText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                        Button(action: ask) {
                            Label(request == nil ? "Ask Mail" : "Asking Mail…", systemImage: "sparkles")
                                .frame(minHeight: 44)
                        }
                        .disabled(request != nil)
                        .accessibilityIdentifier("askMail")
                    }
                }
                .lineLimit(1)
            }
            if let error { Text(error).font(.footnote).foregroundStyle(.secondary) }
            if let answer {
                Text(answer.text).font(.body).textSelection(.enabled)
                if let warning = answer.warning { Text(warning).font(.footnote).foregroundStyle(.secondary) }
                if answer.uncited {
                    Text("This answer has no citations. Open the source messages to verify it.")
                        .font(.footnote).foregroundStyle(.secondary)
                }
                ForEach(answer.sources.indices, id: \.self) { index in
                    let source = answer.sources[index]
                    Button {
                        store.selected = MessageRef(account: source.result.accountId, folder: source.result.folderName, uid: source.result.uid)
                    } label: {
                        Text("[\(index + 1)] \(source.result.subject ?? "No subject") · \(source.source)")
                            .frame(minHeight: 44, alignment: .leading)
                    }
                }
            }
        }
        .buttonStyle(.borderless)
        .alert("Filter by sender", isPresented: $showSender) {
            TextField("Name or email", text: $senderText).autocorrectionDisabled()
            Button("Apply") { store.searchSender = senderText.trimmingCharacters(in: .whitespacesAndNewlines) }
            if !store.searchSender.isEmpty { Button("Clear") { store.searchSender = "" } }
            Button("Cancel", role: .cancel) {}
        }
        .onChange(of: store.listKey) { _, _ in clearAnswer() }
        .onDisappear { clearAnswer() }
    }

    @ViewBuilder private var filters: some View {
        Button {
            senderText = store.searchSender
            showSender = true
        } label: {
            Text(store.searchSender.isEmpty ? "From" : "From \(store.searchSender)").lineLimit(1).frame(minHeight: 44)
        }.accessibilityIdentifier("searchFromFilter")
        Menu {
            Picker("Date", selection: $store.searchDate) {
                ForEach(SearchDate.allCases) { date in Text(date.rawValue).tag(date) }
            }
        } label: {
            Text(store.searchDate == .any ? "Date" : store.searchDate.rawValue).frame(minHeight: 44)
        }.accessibilityIdentifier("searchDateFilter")
        Button {
            store.searchAttachments.toggle()
        } label: {
            Label("Has attachment", systemImage: store.searchAttachments ? "checkmark.circle.fill" : "paperclip")
                .frame(minHeight: 44)
        }
        .accessibilityAddTraits(store.searchAttachments ? .isSelected : [])
        .accessibilityIdentifier("searchAttachmentFilter")
    }

    private func clearAnswer() {
        request?.cancel()
        request = nil
        answer = nil
        error = nil
    }

    private func ask() {
        clearAnswer()
        let query = store.query
        let account = store.account
        request = Task {
            do {
                let result: ScopedMailAnswer = try await store.api.post("/api/answer-mail", body: ["query": query, "account": account])
                guard !Task.isCancelled else { return }
                answer = result
            } catch {
                guard !Task.isCancelled else { return }
                self.error = store.friendly(error)
            }
            request = nil
        }
    }
}
