import Foundation

extension FilePrivacy {
    /// Preserve rendering fields, not camera, GPS, author, dates, thumbnails or maker notes. In particular
    /// a rotated/mirrored file must retain its orientation; resolution and color hints matter too.
    static func tiff(_ data: Data) -> Data? {
        let d = Bytes(data)
        guard d.count >= 8 else { return nil }
        let little = d.has("II", at: 0)
        guard (little || d.has("MM", at: 0)), d.number(2, 2, little: little) == 42 else { return nil }
        struct Field {
            var tag: Int, type: Int, count: Int, value: Data
        }
        func number(_ at: Int, _ size: Int) -> Int { d.number(at, size, little: little) }
        func directory(_ at: Int) -> [Int: Field]? {
            guard at >= 8, at <= d.count - 6 else { return nil }
            let count = number(at, 2)
            guard count <= partLimit, count <= (d.count - at - 6) / 12 else { return nil }
            var fields: [Int: Field] = [:]
            for index in 0..<count {
                let entry = at + 2 + index * 12
                let tag = number(entry, 2), type = number(entry + 2, 2), amount = number(entry + 4, 4)
                let sizes = [1: 1, 2: 1, 3: 2, 4: 4, 5: 8, 6: 1, 7: 1, 8: 2, 9: 4, 10: 8, 11: 4, 12: 8, 13: 4]
                guard fields[tag] == nil, let unit = sizes[type], amount <= d.count / unit else { return nil }
                let length = amount * unit, from = length <= 4 ? entry + 8 : number(entry + 8, 4)
                guard from >= 0, from <= d.count, length <= d.count - from else { return nil }
                fields[tag] = Field(tag: tag, type: type, count: amount, value: d.slice(from..<from + length))
            }
            let next = number(at + 2 + count * 12, 4)
            guard next == 0 || next >= 8 && next <= d.count - 6 else { return nil }
            return fields
        }
        func scalar(_ field: Field) -> Int { Bytes(field.value).number(0, field.type == 3 ? 2 : 4, little: little) }
        func pointer(_ field: Field?) -> Int? {
            guard let field, field.type == 4, field.count == 1 else { return nil }
            return scalar(field)
        }
        let rootAt = number(4, 4)
        guard let root = directory(rootAt) else { return nil }
        var exif: [Int: Field] = [:], interop: [Int: Field] = [:]
        if root[0x8769] != nil {
            guard let at = pointer(root[0x8769]), at != rootAt, let fields = directory(at) else { return nil }
            exif = fields
            if fields[0xa005] != nil {
                guard let next = pointer(fields[0xa005]), next != rootAt, next != at, let fields = directory(next) else { return nil }
                interop = fields
            }
        }
        // A malformed orientation in another directory is ambiguous across readers.
        guard exif[0x112] == nil, interop[0x112] == nil else { return nil }
        let rootTypes: [Int: (Int, [Int])] = [
            0x112: (3, [1]), 0x11a: (5, [1]), 0x11b: (5, [1]), 0x128: (3, [1]),
            0x12d: (3, [256, 768]), 0x13e: (5, [2]), 0x13f: (5, [6]), 0x213: (3, [1]), 0x214: (5, [6]),
        ]
        let exifTypes = [0xa001: (3, [1]), 0xa500: (5, [1])]
        func renderFields(_ fields: [Int: Field], types: [Int: (Int, [Int])]) -> [Field]? {
            var kept: [Field] = []
            for (tag, spec) in types {
                guard let field = fields[tag] else { continue }
                guard field.type == spec.0, spec.1.contains(field.count) else { return nil }
                if field.type == 5 {
                    let values = Bytes(field.value)
                    for index in 0..<field.count where values.number(index * 8 + 4, 4, little: little) == 0 { return nil }
                }
                if tag == 0x112 && !(1...8).contains(scalar(field)) { return nil }
                if tag == 0x128 && !(1...3).contains(scalar(field)) { return nil }
                if tag == 0x213 && !(1...2).contains(scalar(field)) { return nil }
                kept.append(field)
            }
            return kept
        }
        guard let primary = renderFields(root, types: rootTypes), let colors = renderFields(exif, types: exifTypes) else { return nil }
        var compatibility: [Field] = []
        if let index = interop[1] {
            guard index.type == 2, index.count == 4, ["R98\0", "R03\0", "THM\0"].contains(String(decoding: index.value, as: UTF8.self)) else { return nil }
            compatibility.append(index)
        }
        if let version = interop[2] {
            guard version.type == 7, version.count == 4 else { return nil }
            compatibility.append(version)
        }
        func link(_ tag: Int) -> Field { Field(tag: tag, type: 4, count: 1, value: Data(repeating: 0, count: 4)) }
        var groups = [primary, colors, compatibility]
        if !compatibility.isEmpty { groups[1].append(link(0xa005)) }
        if !groups[1].isEmpty { groups[0].append(link(0x8769)) }
        groups = groups.map { $0.sorted { $0.tag < $1.tag } }
        while groups.count > 1 && groups.last?.isEmpty == true { groups.removeLast() }
        var offsets: [Int] = [], valuesAt = 8
        for group in groups { offsets.append(valuesAt); valuesAt += 6 + group.count * 12 }
        var output = Data(little ? [73, 73, 42, 0, 8, 0, 0, 0] : [77, 77, 0, 42, 0, 0, 0, 8]), values = Data()
        for group in groups {
            output.append(integer(group.count, bytes: 2, little: little))
            for field in group {
                output.append(integer(field.tag, bytes: 2, little: little))
                output.append(integer(field.type, bytes: 2, little: little))
                output.append(integer(field.count, little: little))
                if field.tag == 0x8769 || field.tag == 0xa005 {
                    output.append(integer(offsets[field.tag == 0x8769 ? 1 : 2], little: little))
                } else if field.value.count <= 4 {
                    output.append(field.value); output.append(Data(repeating: 0, count: 4 - field.value.count))
                } else {
                    output.append(integer(valuesAt + values.count, little: little))
                    values.append(field.value)
                    if values.count % 2 != 0 { values.append(0) }
                }
            }
            output.append(Data(repeating: 0, count: 4))
        }
        output.append(values)
        return output
    }
}
