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
                    ForEach(Self.entries(accounts, addresses: addressGroups)) { entry in
                        switch entry {
                        case .account(let account):
                            tab(for: account)
                        case .address(let address):
                            tab(for: address)
                        case .folder(let name, let members, let addresses):
                            folderTab(name, members: members, addresses: addresses)
                            if expandedFolders.contains(name) {
                                ForEach(members) { tab(for: $0) }
                                ForEach(addresses) { tab(for: $0) }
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

    /// One strip entry: a loose account or address, or a folder that stands in
    /// for its members. An account folder sits where its first member was.
    enum Entry: Identifiable {
        case account(MailAccount)
        case address(AddressGroup)
        case folder(String, [MailAccount], [AddressGroup])
        var id: String {
            switch self {
            case .account(let account): account.id
            case .address(let group): group.scope
            case .folder(let name, _, _): "folder:\(name)"
            }
        }
        func holds(_ account: String) -> Bool {
            switch self {
            case .account(let own): own.id == account
            case .address: false
            case .folder(_, let members, _): members.contains { $0.id == account }
            }
        }
    }

    static func entries(_ accounts: [MailAccount], addresses: [AddressGroup] = []) -> [Entry] {
        var entries: [Entry] = []
        var seen = Set<String>()
        for account in accounts {
            guard let group = account.group?.trimmingCharacters(in: .whitespacesAndNewlines), !group.isEmpty else {
                entries.append(.account(account))
                continue
            }
            guard seen.insert(group).inserted else { continue }
            entries.append(.folder(group, accounts.filter { $0.group?.trimmingCharacters(in: .whitespacesAndNewlines) == group }, []))
        }
        for address in addresses {
            if let name = address.folder, let index = entries.firstIndex(where: { $0.id == "folder:\(name)" }),
               case .folder(_, let members, let others) = entries[index] {
                entries[index] = .folder(name, members, others + [address])
                continue
            }
            var index = address.after.flatMap { after in entries.firstIndex { $0.holds(after) } }.map { $0 + 1 } ?? entries.count
            // Loose addresses behind the same account keep the Mac's order.
            while index < entries.count, case .address = entries[index] { index += 1 }
            entries.insert(address.folder.map { .folder($0, [], [address]) } ?? .address(address), at: index)
        }
        return entries
    }

    private func tab(for address: AddressGroup) -> some View {
        accountTab(address.name, id: address.scope, accessibilityLabel: "Mail to \(address.name)", dot: address.tint)
    }

    private func tab(for account: MailAccount) -> some View {
        accountTab(Self.displayName(for: account, in: accounts, customNames: customNames), id: account.id, accessibilityLabel: account.email)
    }

    private func folderTab(_ name: String, members: [MailAccount], addresses: [AddressGroup]) -> some View {
        let isOpen = expandedFolders.contains(name)
        // A closed folder still shows that one of its tabs is the selected one.
        let holdsSelection = !isOpen && (members.map(\.id) + addresses.map(\.scope)).contains(selected)
        let noun = addresses.isEmpty ? "accounts" : members.isEmpty ? "addresses" : "tabs"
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
        .accessibilityLabel("\(name) folder, \(members.count + addresses.count) \(noun)")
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
