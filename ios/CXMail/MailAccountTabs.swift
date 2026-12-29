import SwiftUI

struct MailAccountTabs: View {
    let accounts: [MailAccount]
    let addressGroups: [AddressGroup]
    let selected: String
    let customNames: [String: String]
    /// Folder names the user has opened. Every other folder shows as one closed tab.
    let expandedFolders: Set<String>
    let toggleFolder: (String) -> Void
    let select: (String) -> Void

    var body: some View {
        ScrollViewReader { scroll in
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 16) {
                    accountTab("All", id: "", accessibilityLabel: "All accounts")
                    ForEach(addressGroups) { group in
                        accountTab(group.name, id: group.scope, accessibilityLabel: "Mail to \(group.name)", dot: group.tint)
                    }
                    ForEach(Self.entries(accounts)) { entry in
                        switch entry {
                        case .account(let account):
                            tab(for: account)
                        case .folder(let name, let members):
                            folderTab(name, members: members)
                            if expandedFolders.contains(name) {
                                ForEach(members) { tab(for: $0) }
                            }
                        }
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

    static func displayName(for account: MailAccount, in accounts: [MailAccount], customNames: [String: String]) -> String {
        let title = customNames[account.id] ?? account.shortLabel
        let isAmbiguous = accounts.contains {
            $0.id != account.id && (customNames[$0.id] ?? $0.shortLabel).caseInsensitiveCompare(title) == .orderedSame
        }
        return isAmbiguous ? account.email : title
    }

    /// One strip entry: a loose account, or a desktop sidebar folder that
    /// stands in for its members. A folder sits where its first member was.
    enum Entry: Identifiable {
        case account(MailAccount)
        case folder(String, [MailAccount])
        var id: String {
            switch self {
            case .account(let account): account.id
            case .folder(let name, _): "folder:\(name)"
            }
        }
    }

    static func entries(_ accounts: [MailAccount]) -> [Entry] {
        var entries: [Entry] = []
        var seen = Set<String>()
        for account in accounts {
            guard let group = account.group?.trimmingCharacters(in: .whitespacesAndNewlines), !group.isEmpty else {
                entries.append(.account(account))
                continue
            }
            guard seen.insert(group).inserted else { continue }
            entries.append(.folder(group, accounts.filter { $0.group?.trimmingCharacters(in: .whitespacesAndNewlines) == group }))
        }
        return entries
    }

    private func tab(for account: MailAccount) -> some View {
        accountTab(Self.displayName(for: account, in: accounts, customNames: customNames), id: account.id, accessibilityLabel: account.email)
    }

    private func folderTab(_ name: String, members: [MailAccount]) -> some View {
        let isOpen = expandedFolders.contains(name)
        // A closed folder still shows that one of its accounts is the selected one.
        let holdsSelection = !isOpen && members.contains { $0.id == selected }
        return Button {
            toggleFolder(name)
        } label: {
            HStack(spacing: 4) {
                Image(systemName: isOpen ? "folder" : "folder.fill")
                Text(name)
                    .lineLimit(1)
                Image(systemName: isOpen ? "chevron.left" : "chevron.right")
                    .font(.caption2.weight(.semibold))
            }
            .font(.subheadline.weight(holdsSelection ? .semibold : .medium))
            .frame(minWidth: 44, maxWidth: 220, minHeight: 44)
            .contentShape(Rectangle())
            .overlay(alignment: .bottom) {
                if holdsSelection { Capsule().fill(Color.accentColor).frame(height: 2).padding(.bottom, 3) }
            }
        }
        .id("folder:\(name)")
        .foregroundStyle(holdsSelection ? Color.accentColor : .secondary)
        .accessibilityLabel("\(name) folder, \(members.count) accounts")
        .accessibilityValue(isOpen ? "Expanded" : "Collapsed")
        .accessibilityAddTraits(holdsSelection ? .isSelected : [])
        .accessibilityIdentifier("accountFolder-\(name)")
    }

    private func accountTab(_ title: String, id: String, accessibilityLabel: String, dot: Color? = nil) -> some View {
        let isSelected = selected == id
        return Button {
            if !isSelected { select(id) }
        } label: {
            HStack(spacing: 6) {
                if let dot { Circle().fill(dot).frame(width: 6, height: 6) }
                Text(title)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
                .font(.subheadline.weight(isSelected ? .semibold : .medium))
                .frame(minWidth: 44, maxWidth: 220, minHeight: 44)
                .contentShape(Rectangle())
                .overlay(alignment: .bottom) {
                    if isSelected { Capsule().fill(Color.accentColor).frame(height: 2).padding(.bottom, 3) }
                }
        }
        .id(id)
        .foregroundStyle(isSelected ? Color.accentColor : .secondary)
        .accessibilityLabel(accessibilityLabel)
        .accessibilityValue(id.isEmpty || title == accessibilityLabel ? "" : title)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
        .accessibilityIdentifier(id.isEmpty ? "accountTab-all" : "accountTab-\(id)")
    }
}

extension AddressGroup {
    /// The colour picked on the Mac, used only for the dot that ties a row to its tab.
    var tint: Color {
        guard let color, color.count == 7, color.hasPrefix("#"), let rgb = Int(color.dropFirst(), radix: 16) else { return .secondary }
        return Color(red: Double(rgb >> 16 & 255) / 255, green: Double(rgb >> 8 & 255) / 255, blue: Double(rgb & 255) / 255)
    }
}
