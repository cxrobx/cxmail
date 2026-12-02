import SwiftUI

struct DuoLayout: Equatable {
    var split = false
    var overlay = false
    var hinged = false
    var leading: CGFloat = 340
    var gap: CGFloat = 1
    var adjustable: Bool { split && !hinged }

    static var inboxFractionStorageKey: String {
        #if DEBUG
        if ProcessInfo.processInfo.arguments.contains("--uitesting") { return "fixtureInboxSplitFraction" }
        #endif
        return "inboxSplitFraction"
    }

    func inboxWidth(total: CGFloat, fraction: Double, offset: CGFloat = 0) -> CGFloat {
        guard adjustable else { return leading }
        let preferred = fraction.isFinite && fraction > 0 ? total * fraction : leading
        return min(max(300, preferred + offset), total - gap - 300)
    }

    static func resolve(width: CGFloat, height: CGFloat, fold: CGRect?) -> Self {
        // A landscape closed Duo has only 432 usable points of height.
        if width >= 600, height >= 760, height > width {
            return .init(overlay: true, leading: min(400, width * 0.6))
        }
        guard width >= 760, height >= 500 else { return .init() }
        if let fold, fold.height > fold.width, fold.minX >= 300, width - fold.maxX >= 300 {
            return .init(split: true, hinged: true, leading: fold.minX, gap: fold.width)
        }
        return .init(split: true, leading: min(340, max(300, width * 0.38)), gap: 1)
    }
}

extension GeometryProxy {
    var mailLayout: DuoLayout {
        .resolve(width: size.width, height: size.height, fold: mailFold)
    }
    var mailFold: CGRect? {
        var fold: CGRect?
        #if DEBUG
        if ProcessInfo.processInfo.arguments.contains("--uitesting") && ProcessInfo.processInfo.arguments.contains("--duo-wide") {
            fold = CGRect(x: 455.5, y: 0, width: 40, height: 635)
        }
        #endif
        if #available(iOS 27.1, *), fold == nil { fold = reservedRegions(kind: .division).first?.frame }
        return fold
    }
}
