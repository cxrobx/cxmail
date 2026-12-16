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
