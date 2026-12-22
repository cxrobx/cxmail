import SwiftUI

struct MailActionFeedback: View {
    let store: MailStore

    var body: some View {
        HStack(spacing: 12) {
            if let last = store.deferredActions.last {
                let count = store.deferredActions.count
                Text(count == 1 ? last.feedback : "\(count) mailbox changes pending").accessibilityAddTraits(.updatesFrequently)
                Spacer(minLength: 0)
                Button("Undo") { store.undoMailActions() }
                    .fontWeight(.semibold).frame(minWidth: 44, minHeight: 44)
                    .accessibilityIdentifier("undoMailAction")
            } else if let message = store.mutationFeedback {
                Label(message, systemImage: "exclamationmark.circle")
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
                Button { store.mutationFeedback = nil } label: {
                    Image(systemName: "xmark").frame(width: 44, height: 44)
                }.accessibilityLabel("Dismiss mailbox action error")
            } else if let code = store.copiedID {
                Label("Copied \(code)", systemImage: "checkmark.circle")
                    .frame(minHeight: 44).accessibilityIdentifier("copiedID")
                Spacer(minLength: 0)
                    .task(id: code) {
                        try? await Task.sleep(for: .seconds(3))
                        if !Task.isCancelled && store.copiedID == code { store.copiedID = nil }
                    }
            } else if let mark = store.needsUndo {
                Text(mark.kind.title).accessibilityAddTraits(.updatesFrequently)
                Spacer(minLength: 0)
                Button("Undo") {
                    Task {
                        do { try await store.restoreNeeds(mark.id) }
                        catch { store.mutationFeedback = store.friendly(error) }
                    }
                }
                .disabled(store.needsBusy)
                .fontWeight(.semibold).frame(minWidth: 44, minHeight: 44)
                .accessibilityIdentifier("undoNeedsMark")
                .task(id: mark.id) {
                    try? await Task.sleep(for: .seconds(8))
                    if !Task.isCancelled && store.needsUndo?.id == mark.id { store.needsUndo = nil }
                }
            }
        }
        .font(.subheadline)
        .buttonStyle(.borderless)
        .padding(.leading, 14)
        .padding(.trailing, 10)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .padding(.horizontal, 12)
        .padding(.bottom, 8)
    }
}

/// A linked draft or email being looked up. The mini answers at once when it has
/// it; after that it is syncing the mail in, which can take 25 seconds, so say
/// so and offer a way out.
struct LinkProgress: View {
    let noun: String
    let cancel: () -> Void
    @State private var fetching = false

    var body: some View {
        HStack(spacing: 12) {
            ProgressView()
            Text(fetching ? "Fetching \(noun)…" : "Opening linked \(noun)…").font(.subheadline)
            Spacer(minLength: 0)
            if fetching {
                Button("Cancel", action: cancel).buttonStyle(.borderless)
                    .frame(minWidth: 44, minHeight: 44).accessibilityIdentifier("cancelLink")
            }
        }
        .task {
            try? await Task.sleep(for: .seconds(1.5))
            if !Task.isCancelled { fetching = true }
        }
    }
}
