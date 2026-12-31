import SwiftUI

struct ReadVisibilityPreference: PreferenceKey {
    static var defaultValue: ReadVisibility.Layout { .init() }
    static func reduce(value: inout ReadVisibility.Layout, nextValue: () -> ReadVisibility.Layout) {
        value.merge(nextValue())
    }
}

extension View {
    /// Lazy row appearance includes prefetched offscreen rows; use their actual viewport frames.
    @ViewBuilder func readVisibilityFrame(_ target: ReadVisibility.Target?, in space: UUID) -> some View {
        if let target {
            background {
                GeometryReader { geometry in
                    Color.clear.preference(key: ReadVisibilityPreference.self,
                        value: .init(frames: [target: geometry.frame(in: .named(space))]))
                }
            }
        } else { self }
    }

    func readVisibilityViewport(generation: Int) -> some View {
        background {
            GeometryReader { geometry in
                Color.clear.preference(key: ReadVisibilityPreference.self, value: .init(generation: generation, viewport: geometry.size))
            }
        }
    }
}
