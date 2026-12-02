import SwiftUI

struct MailAccountTabs: View {
    let accounts: [MailAccount]
    let selected: String
    let select: (String) -> Void

    var body: some View {
        ScrollViewReader { scroll in
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 16) {
                    accountTab("All", id: "", accessibilityLabel: "All accounts")
                    ForEach(accounts) { account in
                        accountTab(Self.displayName(for: account, in: accounts), id: account.id, accessibilityLabel: account.email)
                    }
                }
            }
            .contentMargins(.horizontal, 12, for: .scrollContent)
            .accessibilityIdentifier("accountTabs")
            .onChange(of: selected, initial: true) { _, account in
                scroll.scrollTo(account, anchor: .center)
            }
        }
    }

    static func displayName(for account: MailAccount, in accounts: [MailAccount]) -> String {
        let isAmbiguous = accounts.contains {
            $0.id != account.id && $0.shortLabel.caseInsensitiveCompare(account.shortLabel) == .orderedSame
        }
        return isAmbiguous ? account.email : account.shortLabel
    }

    private func accountTab(_ title: String, id: String, accessibilityLabel: String) -> some View {
        let isSelected = selected == id
        return Button {
            if !isSelected { select(id) }
        } label: {
            Text(title)
                .font(.subheadline.weight(isSelected ? .semibold : .medium))
                .lineLimit(1)
                .truncationMode(.middle)
                .frame(minWidth: 44, maxWidth: 220, minHeight: 44)
                .contentShape(Rectangle())
                .overlay(alignment: .bottom) {
                    if isSelected { Capsule().fill(Color.accentColor).frame(height: 2).padding(.bottom, 3) }
                }
        }
        .id(id)
        .foregroundStyle(isSelected ? Color.accentColor : .secondary)
        .accessibilityLabel(accessibilityLabel)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
        .accessibilityIdentifier(id.isEmpty ? "accountTab-all" : "accountTab-\(id)")
    }
}
