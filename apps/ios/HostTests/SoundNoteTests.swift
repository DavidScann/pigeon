import Foundation

@main enum SoundNoteTests {
    static func check(_ value: Bool, _ words: String) { precondition(value, words) }

    static func main() {
        policy()
        waveform()
        check(SoundNote.name("My song.mp3") == "My song.m4a", "conversion keeps the title and changes its extension")
        check(SoundNote.name("..") == "Audio.m4a", "empty titles get a useful default")
        check(SoundNote.name("/private\\title:clip\n.wav") == "_private_title_clip_.m4a", "path and control characters are not sent in a name")
        check(SoundNote.name(String(repeating: "s", count: 500) + ".flac").count == 200, "converted names respect the existing length bound")
        print("SoundNote: finite duration/format/bitrate/size policy, bounded waveform, silence, envelope and converted names passed")
    }

    static func policy() {
        let cap = SoundNote.mostBytes
        let stereo = SoundNote.plan(seconds: 60, sampleRate: 48_000, channels: 2, most: 100_000_000)!
        check(stereo.bitRate == 128_000 && stereo.mostBytes == cap && stereo.channels == 2, "ordinary stereo matches Android's best bitrate and 8 MiB cap")
        let mono = SoundNote.plan(seconds: 60, sampleRate: 44_100, channels: 1, most: cap)!
        check(mono.bitRate == 96_000 && mono.sampleRate == 44_100 && mono.channels == 1, "mono keeps Android's 96 kbps cap")
        let high = SoundNote.plan(seconds: 60, sampleRate: 192_000, channels: 6, most: cap)!
        check(high.sampleRate == 48_000 && high.channels == 1, "high-rate multichannel sound is resampled and brought together")
        let low = SoundNote.plan(seconds: 60, sampleRate: 8_000, channels: 1, most: cap)!
        check(low.sampleRate == 44_100, "low-rate recordings get an AAC-compatible output rate")
        let long = SoundNote.plan(seconds: 1_000, sampleRate: 48_000, channels: 2, most: cap)!
        check(long.bitRate >= 48_000 && long.bitRate < 128_000, "long audio reduces the rate to fit the whole sound")
        let boundary = SoundNote.plan(seconds: SoundNote.maximumSeconds, sampleRate: 48_000, channels: 2, most: cap)!
        check(boundary.bitRate == 48_000, "the last fitting duration retains the minimum useful bitrate")
        check(SoundNote.plan(seconds: SoundNote.maximumSeconds.nextUp, sampleRate: 48_000, channels: 2, most: cap) == nil, "overlong sound falls back rather than truncating")
        check(SoundNote.plan(seconds: 60, sampleRate: 48_000, channels: 2, most: 500_000)!.bitRate == 63_333, "a smaller caller budget is obeyed")
        check(SoundNote.plan(seconds: 60, sampleRate: 48_000, channels: 2, most: 100_000) == nil, "insufficient quality falls back")
        for seconds in [0.0, -1, .nan, .infinity, -.infinity, Double.greatestFiniteMagnitude] {
            check(SoundNote.plan(seconds: seconds, sampleRate: 48_000, channels: 1, most: cap) == nil, "invalid timelines cannot reach numeric conversions or allocations")
        }
        for rate in [0.0, -1, 7_999, 384_001, .nan, .infinity] {
            check(SoundNote.plan(seconds: 1, sampleRate: rate, channels: 1, most: cap) == nil, "unsafe decoder rates fall back")
        }
        for channels in [Int.min, -1, 0, 33, Int.max] {
            check(SoundNote.plan(seconds: 1, sampleRate: 48_000, channels: channels, most: cap) == nil, "input buffers cannot grow with unbounded channels")
        }
        for most in [Int.min, -1, 0] {
            check(SoundNote.plan(seconds: 1, sampleRate: 48_000, channels: 1, most: most) == nil, "invalid byte budgets are refused")
        }
        check(SoundNote.plan(seconds: .leastNonzeroMagnitude, sampleRate: 48_000, channels: 1, most: Int.max)?.bitRate == 96_000, "tiny durations never overflow bitrate arithmetic")
        check(SoundNote.accepts(seconds: 60.02, bytes: cap, plan: stereo), "reopened final bytes at the limit are accepted")
        for bytes in [0, -1, cap + 1] { check(!SoundNote.accepts(seconds: 60, bytes: bytes, plan: stereo), "final container bytes are authoritative") }
        for seconds in [0.0, 30, 61, .nan, .infinity] {
            check(!SoundNote.accepts(seconds: seconds, bytes: 100, plan: stereo), "incomplete, stretched or invalid output cannot become a voice message")
        }
        check(!SoundNote.accepts(seconds: 999, bytes: 100, plan: long), "a long source does not allow seconds of truncation as a percentage tolerance")
    }

    static func waveform() {
        var empty = SoundNote.Shape(sampleRate: 100)
        check(empty.finished().isEmpty, "no decoded frames cannot become a voice message")
        check(!empty.add(.nan) && !empty.add(.infinity), "invalid decoded PCM is refused")
        var silence = SoundNote.Shape(sampleRate: 100)
        for _ in 0..<201 { check(silence.add(0), "synthetic sample accepted") }
        let quiet = silence.finished()
        check(quiet.count == 22 && quiet.first == 3 && quiet.dropFirst().allSatisfy { $0 == 0 }, "silence keeps a ceiling duration and zero heights")
        check(silence.finished() == quiet, "finishing does not duplicate a partial window")
        var nearSilent = SoundNote.Shape(sampleRate: 100)
        for _ in 0..<10 { nearSilent.add(0.0001) }
        check(nearSilent.finished() == [1, 1], "near silence is not drawn as full volume")
        var varying = SoundNote.Shape(sampleRate: 100)
        for level in 0..<100 { for _ in 0..<10 { varying.add(Float(level + 1) / 100) } }
        let bars = varying.finished()
        check(bars.count == 65 && bars.first == 10 && bars.last == 100, "longer timelines collapse to Android's 64 bars")
        check(zip(bars.dropFirst(), bars.dropFirst(2)).allSatisfy { $0 <= $1 }, "the increasing envelope preserves its time order")
        var clipped = SoundNote.Shape(sampleRate: 100)
        for _ in 0..<10 { clipped.add(-2) }
        check(clipped.finished() == [1, 100], "over-range samples cannot overflow heights")
        // A low synthetic rate reaches the real duration bound without a large fixture or allocation.
        var bounded = SoundNote.Shape(sampleRate: 10)
        for _ in 0..<Int(SoundNote.maximumSeconds * 10) { check(bounded.add(0.5), "frames below the duration cap accepted") }
        check(!bounded.add(0.5), "a decoder with a false length cannot grow the envelope forever")
        check(bounded.finished().count == 65, "maximum-length audio still states at most 64 bars")
    }
}
