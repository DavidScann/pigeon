import SwiftUI

/// An adjustable 100 ms clip slider with Android's 5-second accessibility steps and best-part marks.
struct SongClipTimeline: View {
    @Binding var selection: SongSelection
    let position: Int
    let move: (Int, Bool) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(SongTimeline.range(selection)).font(.title3.weight(.semibold).monospacedDigit())
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("song.range")
            Slider(value: Binding(get: { Double(selection.from) }, set: { wanted in
                guard wanted.isFinite else { return }
                move(SongTimeline.start(Int(wanted), duration: selection.track.duration), false)
            }), in: 0...Double(max(1, selection.track.latest)), step: 100, onEditingChanged: { editing in
                move(selection.from, !editing)
            })
            .frame(minHeight: 44)
            .disabled(selection.track.latest == 0).accessibilityLabel("Where the part starts")
            .accessibilityValue(SongTimeline.range(selection)).accessibilityIdentifier("song.position")
            .accessibilityAdjustableAction { direction in
                let delta: Int
                switch direction { case .increment: delta = SongTimeline.step; case .decrement: delta = -SongTimeline.step; @unknown default: return }
                move(SongTimeline.start(selection.from + delta, duration: selection.track.duration), true)
            }
            ProgressView(value: Double(max(0, min(SongTimeline.part, position - selection.from))),
                         total: Double(max(1, min(SongTimeline.part, selection.track.duration - selection.from))))
                .accessibilityLabel("Music preview progress")
            if !selection.track.points.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    Text("Recommended parts").font(.subheadline).foregroundStyle(.secondary)
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack {
                            ForEach(selection.track.points, id: \.self) { point in
                                Button { move(point, true) } label: {
                                    Text(SongTimeline.clock(point)).font(.body.monospacedDigit()).frame(minWidth: 44, minHeight: 44)
                                }
                                    .buttonStyle(.bordered).tint(point == selection.from ? Color.pigeon : .secondary)
                                    .accessibilityLabel("Recommended part at " + SongTimeline.clock(point))
                            }
                        }
                    }
                }
            }
        }
    }
}
