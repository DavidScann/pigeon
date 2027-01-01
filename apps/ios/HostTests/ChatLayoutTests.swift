import Foundation

@main enum ChatLayoutTests {
    struct Failure: Error { let message: String }

    private static func expect(_ condition: @autoclosure () -> Bool, _ message: String) throws {
        if !condition() { throw Failure(message: message) }
    }

    static func main() throws {
        let action = CGSize(width: 44, height: 44)
        func layout(_ width: CGFloat, attachments: CGFloat = 176, field: CGFloat = 124, height: CGFloat = 44) -> ChatComposerMetrics {
            ChatComposerMetrics(width: width, attachments: CGSize(width: attachments, height: attachments > 0 ? 44 : 0),
                                action: action, minimumFieldWidth: field, fieldHeight: height)
        }

        try expect(!layout(377).wrapped && layout(377).height == 44, "Standard phone keeps one compact row")
        try expect(layout(304).wrapped, "320pt phone moves attachments above the field")
        try expect(layout(377, field: 200).wrapped, "Large text gets room to type on a standard phone")
        try expect(!layout(704, field: 360).wrapped, "Wide iPad chat keeps controls on one row")
        try expect(!layout(304, attachments: 44).wrapped, "Typing collapses attachments into the existing affordance")
        try expect(layout(304, attachments: 44, field: 248).wrapped, "Even collapsed controls reflow for very large text")

        var cases = 0
        // Every supported phone width, narrow iPad window, and the readable iPad column;
        // each with expanded/collapsed/editing controls, larger text, and multiline drafts.
        for width: CGFloat in [304, 344, 359, 377, 398, 414, 484, 584, 704] {
            for attachments: CGFloat in [176, 44, 0] {
                for minimum: CGFloat in [124, 160, 200, 248, 360] {
                    for height: CGFloat in [44, 72, 120, 200] {
                        let measured = layout(width, attachments: attachments, field: minimum, height: height)
                        let field = CGRect(origin: measured.fieldOrigin, size: CGSize(width: measured.fieldWidth, height: height))
                        let send = CGRect(origin: measured.actionOrigin, size: action)
                        let bounds = CGRect(x: 0, y: 0, width: width, height: measured.height)
                        try expect(bounds.contains(field) && bounds.contains(send), "Composer must fit its container at \(width)pt")
                        try expect(!field.intersects(send) && send.minX - field.maxX >= 4, "Send must never overlap the text field")
                        try expect(field.width >= min(minimum, width - 48), "The field receives available readable width")
                        try expect(field.maxY == send.maxY, "Multiline drafts keep Send aligned to the last line")
                        if attachments > 0 {
                            let tools = CGRect(origin: measured.attachmentOrigin, size: measured.attachments)
                            try expect(bounds.contains(tools), "Attachment targets remain in the container")
                            try expect(!tools.intersects(field) && !tools.intersects(send), "Attachment actions never overlap writing or sending")
                            if measured.wrapped {
                                try expect(field.minX == 0 && field.minY - tools.maxY == 4, "Wrapped field uses the leading edge with one small row gap")
                            } else {
                                try expect(tools.maxY == send.maxY, "Single-row targets stay bottom aligned")
                            }
                        } else {
                            try expect(field.minX == 0 && measured.height == height, "Editing leaves no empty attachment gutter or row")
                        }
                        cases += 1
                    }
                }
            }
        }
        print("Chat layout: \(cases) phone/iPad, attachment, Dynamic Type and multiline geometry cases passed")
    }
}
