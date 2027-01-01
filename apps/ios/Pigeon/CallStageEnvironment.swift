#if os(iOS)
import SwiftUI

private struct CallStageInsetsKey: EnvironmentKey {
    static let defaultValue = EdgeInsets()
}

private struct CallStageLockedKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    var callStageReservedInsets: EdgeInsets {
        get { self[CallStageInsetsKey.self] }
        set { self[CallStageInsetsKey.self] = newValue }
    }

    var callStageIsLocked: Bool {
        get { self[CallStageLockedKey.self] }
        set { self[CallStageLockedKey.self] = newValue }
    }
}

extension View {
    /// Extra space occupied by controls/header inside the stage's system-safe rectangle.
    /// Do not include system safe areas or the preview's own 12-point margin.
    func callStageInsets(_ insets: EdgeInsets) -> some View {
        environment(\.callStageReservedInsets, insets)
    }

    /// Obscures both pictures immediately; it never changes capture or call state.
    func callStageLocked(_ locked: Bool) -> some View {
        environment(\.callStageIsLocked, locked)
    }
}

extension CallStageInsets {
    init(_ insets: EdgeInsets) {
        self.init(top: insets.top, leading: insets.leading, bottom: insets.bottom, trailing: insets.trailing)
    }
}
#endif
