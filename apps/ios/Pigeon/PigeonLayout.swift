import SwiftUI

extension View {
    /// Let the system lay out headers and footers. Only tighten the space between groups.
    @ViewBuilder func pigeonGroups() -> some View {
        if #available(iOS 17.0, *) {
            self.listSectionSpacing(.compact)
                .contentMargins(.top, 8, for: .scrollContent)
        } else {
            self
        }
    }

    /// A plain list can span an entire iPad window. Keep names and their metadata together.
    func pigeonList() -> some View {
        pigeonListMargins()
            .listStyle(.plain)
            .frame(maxWidth: 760)
            .frame(maxWidth: .infinity)
    }

    @ViewBuilder private func pigeonListMargins() -> some View {
        if #available(iOS 17.0, *) {
            self.contentMargins(.top, 0, for: .scrollContent)
        } else {
            self
        }
    }

    /// Photo rows supply their own height. Replace, instead of stacking, the list padding.
    func pigeonPhotoRow(vertical: CGFloat = 6) -> some View {
        listRowInsets(EdgeInsets(top: vertical, leading: 16, bottom: vertical, trailing: 16))
    }
}

/// Keep a prompt and its actions together, and allow scrolling in a short window or with large text.
struct PigeonPrompt<Content: View>: View {
    @ViewBuilder let content: () -> Content

    var body: some View {
        GeometryReader { space in
            ScrollView {
                VStack(spacing: 12, content: content)
                    .multilineTextAlignment(.center)
                    .frame(maxWidth: 440)
                    .padding(20)
                    .frame(maxWidth: .infinity, minHeight: space.size.height)
            }
        }
    }
}

/// At accessibility sizes, give both the label and its action the whole line.
struct PigeonLine<Content: View>: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    @ViewBuilder let content: () -> Content

    var body: some View {
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4))
            : AnyLayout(HStackLayout(spacing: 8))
        layout { content() }
    }
}
