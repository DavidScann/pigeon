import Foundation
import CoreFoundation

/// The catalog and clip use milliseconds, just as Android and the existing note API do.
struct SongTrack: Identifiable, Equatable {
    let id: String
    let duration: Int
    let section: String
    let title: String
    let artist: String
    var points: [Int] = []

    var latest: Int { max(0, duration - SongTimeline.part) }

    static func read(_ lines: [String]) -> [SongTrack] {
        var ids = Set<String>()
        return lines.prefix(200).compactMap { line in
            let fields = line.split(separator: "\t", maxSplits: 4, omittingEmptySubsequences: false).map(String.init)
            guard fields.count == 5, SongWire.identifier(fields[0]),
                  let duration = Int(fields[1]), (1...Int(Int32.max)).contains(duration),
                  !fields[3].isEmpty, ids.insert(fields[0]).inserted else { return nil }
            return SongTrack(id: fields[0], duration: duration, section: fields[2], title: fields[3], artist: fields[4])
        }
    }

    static func highlights(_ lines: [String]) -> [String: [Int]] {
        var result: [String: [Int]] = [:]
        for line in lines.prefix(200) {
            let fields = line.split(separator: "\t", maxSplits: 1, omittingEmptySubsequences: false)
            guard fields.count == 2, SongWire.identifier(String(fields[0])) else { continue }
            let pieces = fields[1].split(separator: ",", omittingEmptySubsequences: false)
            let values = pieces.prefix(200).compactMap { Int($0) }
            guard values.count == pieces.count, values.allSatisfy({ (0...Int(UInt32.max)).contains($0) }) else { continue }
            result[String(fields[0])] = values
        }
        return result
    }
}

struct SongSelection: Equatable {
    var track: SongTrack
    var from: Int
    var valid: Bool { SongWire.identifier(track.id) && track.duration > 0 && (0...track.latest).contains(from) }

    init(track: SongTrack, from: Int? = nil) {
        self.track = track
        self.from = SongTimeline.start(from ?? track.points.first ?? 0, duration: track.duration)
    }
}

enum SongTimeline {
    static let part = 30_000
    static let step = 5_000

    static func start(_ wanted: Int, duration: Int) -> Int { min(max(0, duration - part), max(0, wanted)) }
    static func points(_ points: [Int], duration: Int) -> [Int] {
        var seen = Set<Int>()
        return points.map { start($0, duration: duration) }.filter { seen.insert($0).inserted }
    }
    static func clock(_ milliseconds: Int) -> String {
        let seconds = max(0, milliseconds) / 1_000
        return "\(seconds / 60):" + String(format: "%02d", seconds % 60)
    }
    static func range(_ selection: SongSelection) -> String {
        clock(selection.from) + " – " + clock(min(selection.track.duration, selection.from + part))
    }
}

enum SongWire {
    static func identifier(_ value: String) -> Bool {
        !value.isEmpty && value.utf8.count <= 32 && value.utf8.allSatisfy { (48...57).contains($0) }
    }

    /// JSON booleans and fractional numbers must never turn into a length or a start time.
    static func integer(_ value: Any?) -> Int? {
        guard let number = value as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID(),
              number.doubleValue.isFinite, number.doubleValue.rounded(.towardZero) == number.doubleValue,
              number.doubleValue >= 0, number.doubleValue <= Double(UInt32.max) else { return nil }
        return Int(number.uint32Value)
    }
}
