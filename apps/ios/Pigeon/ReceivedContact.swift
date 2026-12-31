import Foundation

/// Only the fields received in a message. Preparing an editor never reads the address book.
struct ReceivedContact: Equatable {
    let name: String
    let phones, emails: [String]

    init(name: String, phones: [String], emails: [String]) {
        self.name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        self.phones = Self.fields(phones)
        self.emails = Self.fields(emails)
    }

    var isEmpty: Bool { name.isEmpty && phones.isEmpty && emails.isEmpty }

    private static func fields(_ values: [String]) -> [String] {
        var seen: Set<String> = []
        return values.compactMap { value in
            let field = value.trimmingCharacters(in: .whitespacesAndNewlines)
            return !field.isEmpty && seen.insert(field).inserted ? field : nil
        }
    }

    /// Include the account generation so switching away and back cannot revive an old editor.
    struct Scope: Equatable {
        let account: String
        let generation: Int

        init?(account: String?, generation: Int, unlocked: Bool, foreground: Bool,
              changingAccount: Bool, protectedDataAvailable: Bool) {
            guard let account, !account.isEmpty, unlocked, foreground, !changingAccount, protectedDataAvailable else { return nil }
            self.account = account
            self.generation = generation
        }
    }

    struct Presentation: Identifiable {
        let id = UUID()
        let contact: ReceivedContact
        let scope: Scope
    }

    struct State {
        private(set) var presentation: Presentation?

        @discardableResult mutating func begin(_ contact: ReceivedContact, in scope: Scope?) -> Bool {
            guard presentation == nil, !contact.isEmpty, let scope else { return false }
            presentation = Presentation(contact: contact, scope: scope)
            return true
        }

        mutating func reconcile(_ scope: Scope?) {
            if presentation?.scope != scope { cancel() }
        }

        /// A late native delegate callback must not close a newer presentation.
        mutating func finish(_ id: UUID) {
            if presentation?.id == id { cancel() }
        }

        mutating func cancel() { presentation = nil }
    }
}
