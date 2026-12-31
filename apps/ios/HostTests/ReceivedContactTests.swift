import Foundation

@main struct ReceivedContactTests {
    @MainActor static func main() {
        let test = Checks()
        payload(test)
        policy(test)
        mapping(test)
        completion(test)
        lifecycle(test)
        adapter(test)
        print("ReceivedContact: \(test.count) synthetic checks passed")
    }

    private static let sample = ReceivedContact(name: "  Nguyễn Minh 🕊️  ",
        phones: [" +1 (202) 555-0100 ext. 7 ", "", "+84 90 555 0101", "+1 (202) 555-0100 ext. 7"],
        emails: [" Person+chat@EXAMPLE.invalid ", " \n", "other@example.invalid", "Person+chat@EXAMPLE.invalid"])

    private static func scope(account: String? = "synthetic-a", generation: Int = 4, unlocked: Bool = true,
                              foreground: Bool = true, changingAccount: Bool = false, protected: Bool = true) -> ReceivedContact.Scope? {
        ReceivedContact.Scope(account: account, generation: generation, unlocked: unlocked, foreground: foreground,
                              changingAccount: changingAccount, protectedDataAvailable: protected)
    }

    @MainActor private static func payload(_ test: Checks) {
        test.check(sample.name == "Nguyễn Minh 🕊️", "trim display name without guessing its parts")
        test.check(sample.phones == ["+1 (202) 555-0100 ext. 7", "+84 90 555 0101"], "preserve full phone values, order and extensions; remove empty duplicates")
        test.check(sample.emails == ["Person+chat@EXAMPLE.invalid", "other@example.invalid"], "preserve email case and plus addressing")
        test.check(!sample.isEmpty, "received values are editable")
        let blank = ReceivedContact(name: " \n", phones: ["\t", ""], emails: [" "])
        test.check(blank.isEmpty, "no synthetic name or fake empty fields")
        var state = ReceivedContact.State()
        test.check(!state.begin(blank, in: scope()) && state.presentation == nil, "empty card cannot create a blank contact")
        for contact in [ReceivedContact(name: "A name only", phones: [], emails: []),
                        ReceivedContact(name: "", phones: ["5550100"], emails: []),
                        ReceivedContact(name: "", phones: [], emails: ["someone@example.invalid"])] {
            test.check(state.begin(contact, in: scope()), "name-only, phone-only and email-only cards can be added")
            test.check(state.presentation?.contact == contact, "snapshot contains only received data")
            state.cancel()
        }
    }

    @MainActor private static func policy(_ test: Checks) {
        test.check(scope() != nil, "unlocked foreground account is eligible")
        let unavailable = [scope(account: nil), scope(account: ""), scope(unlocked: false), scope(foreground: false),
                           scope(changingAccount: true), scope(protected: false)]
        for blocked in unavailable {
            test.check(blocked == nil, "signed-out, locked, inactive, account-busy or protected-data scope refused")
            var state = ReceivedContact.State()
            test.check(!state.begin(sample, in: blocked), "ineligible action does not start an editor")
        }
        var state = ReceivedContact.State()
        test.check(state.begin(sample, in: scope()), "eligible action opens once")
        let original = state.presentation!
        test.check(!state.begin(sample, in: scope()), "duplicate taps cannot stack editors")
        state.reconcile(scope())
        test.check(state.presentation?.id == original.id, "ordinary row refresh keeps current editor")
        state.finish(UUID())
        test.check(state.presentation?.id == original.id, "unrelated completion cannot dismiss current editor")
        state.finish(original.id)
        test.check(state.presentation == nil, "native Done and Cancel finish the matching presentation")
        for changed in [scope(account: "synthetic-b"), scope(generation: 6), nil] {
            _ = state.begin(sample, in: scope())
            state.reconcile(changed)
            test.check(state.presentation == nil, "account, round-trip generation or privacy change retires the editor")
        }
        _ = state.begin(sample, in: scope(generation: 6))
        let reopened = state.presentation!
        state.finish(original.id)
        test.check(state.presentation?.id == reopened.id && reopened.id != original.id, "late prior callback cannot close a new editor")
        state.cancel()
        state.reconcile(scope())
        test.check(state.presentation == nil, "unlocking or returning never reopens canceled contact data")
    }

    @MainActor private static func make(_ test: Checks, allowed: @escaping () -> Bool = { true },
                                       finished: @escaping (UUID) -> Void = { _ in }) -> ReceivedContactEditorController {
        var state = ReceivedContact.State()
        _ = state.begin(sample, in: scope())
        let controller = ReceivedContactEditorController(presentation: state.presentation!, allowed: allowed, finished: finished)
        test.check(controller.navigation.viewControllers.isEmpty, "preparing presentation does not create contact UI")
        controller.start()
        return controller
    }

    @MainActor private static func mapping(_ test: Checks) {
        let controller = make(test)
        let editor = controller.navigation.viewControllers[0] as! CNContactViewController
        let contact = editor.contact as! CNMutableContact
        test.check(contact.givenName == sample.name, "native contact gets the complete received name")
        test.check(contact.phoneNumbers.map(\.value.stringValue) == sample.phones, "native contact gets every phone without dialing normalization")
        test.check(contact.emailAddresses.map { $0.value as String } == sample.emails, "native contact gets every email")
        test.check(contact.phoneNumbers.allSatisfy { $0.label == CNLabelOther }
            && contact.emailAddresses.allSatisfy { $0.label == CNLabelOther }, "no invented mobile, work or home labels")
        test.check(editor.allowsEditing && !editor.allowsActions, "native editable new-contact form without external actions")
        test.check(editor.delegate === controller && controller.navigation.isModalInPresentation, "native Cancel/Done delegate and unsaved-form swipe guard")
        controller.start()
        test.check(controller.navigation.viewControllers[0] === editor, "repeated start leaves one form")
        controller.stop()
        test.check(editor.delegate == nil, "teardown detaches native callback")
    }

    @MainActor private static func completion(_ test: Checks) {
        for completed in [nil, CNContact()] {
            var calls: [UUID] = []
            let controller = make(test, finished: { calls.append($0) })
            let editor = controller.navigation.viewControllers[0] as! CNContactViewController
            controller.contactViewController(CNContactViewController(forNewContact: nil), didCompleteWith: completed)
            test.check(calls.isEmpty && !controller.navigation.view.isHidden, "unrelated native controller ignored")
            controller.contactViewController(editor, didCompleteWith: completed)
            test.check(calls.count == 1, "native Cancel or Done dismisses without an app-owned save")
            test.check(controller.navigation.view.isHidden && !controller.navigation.view.isUserInteractionEnabled, "completion hides and disables native data immediately")
            test.check(controller.navigation.view.endedEditing && !(controller.navigation.viewControllers[0] is CNContactViewController), "keyboard and received contact form discarded")
            controller.contactViewController(editor, didCompleteWith: completed)
            NotificationCenter.default.post(name: UIApplication.didEnterBackgroundNotification, object: nil)
            test.check(calls.count == 1, "late Done, Cancel and lifecycle callbacks are idempotent")
        }
    }

    @MainActor private static func lifecycle(_ test: Checks) {
        for event in [UIApplication.willResignActiveNotification, UIApplication.didEnterBackgroundNotification,
                      UIApplication.protectedDataWillBecomeUnavailableNotification] {
            var calls = 0
            let controller = make(test, finished: { _ in calls += 1 })
            let editor = controller.navigation.viewControllers[0] as! CNContactViewController
            let child = UIViewController()
            controller.navigation.presentedViewController = child
            NotificationCenter.default.post(name: event, object: nil)
            test.check(calls == 1 && controller.navigation.view.isHidden, "privacy notification synchronously hides and closes form")
            test.check(child.dismissals == 1 && editor.delegate == nil, "privacy teardown dismisses any nested native UI")
            controller.start()
            controller.contactViewController(editor, didCompleteWith: CNContact())
            test.check(calls == 1 && !(controller.navigation.viewControllers[0] is CNContactViewController), "closed editor cannot restart or accept late native completion")
        }
        var calls = 0
        let creations = CNContactViewController.creations
        let blocked = make(test, allowed: { false }, finished: { _ in calls += 1 })
        test.check(blocked.navigation.view.isHidden && !(blocked.navigation.viewControllers[0] is CNContactViewController), "stale presentation is blocked before creating ContactsUI")
        test.check(CNContactViewController.creations == creations, "ineligible construction never instantiates a native contact editor")
        test.check(calls == 0, "construction does not mutate SwiftUI presentation state")
        let controller = make(test, finished: { _ in calls += 1 })
        let editor = controller.navigation.viewControllers[0] as! CNContactViewController
        controller.refresh(allowed: { false })
        test.check(controller.navigation.view.isHidden && editor.delegate == nil, "account or lock change hides form during SwiftUI update")
        test.check(calls == 0, "view update leaves dismissal state to owning binding")
        controller.refresh(allowed: { true })
        controller.start()
        test.check(!(controller.navigation.viewControllers[0] is CNContactViewController), "account returning does not resurrect retired UI")
        controller.contactViewController(editor, didCompleteWith: nil)
        test.check(calls == 0, "callback after dismantle is ignored")
        weak var released: ReceivedContactEditorController?
        do {
            let temporary = make(test)
            released = temporary
        }
        test.check(released == nil, "notification observers do not keep editor alive")
    }

    @MainActor private static func adapter(_ test: Checks) {
        let model = Model()
        test.check(ReceivedContact.Scope.current(model, foreground: true) == scope(), "production model adapter preserves account and generation")
        test.check(ReceivedContact.Scope.current(model, foreground: false) == nil, "scene activity is required")
        for phase in [UIApplication.State.inactive, .background] {
            UIApplication.shared.applicationState = phase
            test.check(ReceivedContact.Scope.current(model, foreground: true) == nil, "live UIKit activity closes a captured foreground scope")
        }
        UIApplication.shared.applicationState = .active
        UIApplication.shared.isProtectedDataAvailable = false
        test.check(ReceivedContact.Scope.current(model, foreground: true) == nil, "live protected-data state is required")
        UIApplication.shared.isProtectedDataAvailable = true
        model.hidden = true
        test.check(ReceivedContact.Scope.current(model, foreground: true) == nil, "live app-lock state is required")
        model.hidden = false
        model.accountBusy = true
        test.check(ReceivedContact.Scope.current(model, foreground: true) == nil, "account transition refuses editor")
        model.accountBusy = false
        var state = ReceivedContact.State()
        _ = state.begin(sample, in: ReceivedContact.Scope.current(model, foreground: true))
        let presentation = state.presentation!
        let view = ReceivedContactEditor(presentation: presentation, allowed: {
            presentation.scope == ReceivedContact.Scope.current(model, foreground: true)
        }, finished: { state.finish($0) })
        let coordinator = view.makeCoordinator()
        let context = ReceivedContactEditor.Context(coordinator: coordinator)
        let navigation = view.makeUIViewController(context: context)
        test.check(navigation === coordinator.navigation && navigation.viewControllers[0] is CNContactViewController, "SwiftUI adapter returns its own native navigation controller")
        view.updateUIViewController(navigation, context: context)
        test.check(!navigation.view.isHidden, "matching live account keeps adapter open")
        model.accountGeneration += 1
        view.updateUIViewController(navigation, context: context)
        test.check(navigation.view.isHidden && !(navigation.viewControllers[0] is CNContactViewController), "model generation change hides adapter before sheet dismissal")
        test.check(state.presentation?.id == presentation.id, "representable update never writes SwiftUI state")
        state.reconcile(ReceivedContact.Scope.current(model, foreground: true))
        test.check(state.presentation == nil, "owner reconciles and dismisses the retired adapter")
        ReceivedContactEditor.dismantleUIViewController(navigation, coordinator: coordinator)
        model.accountGeneration -= 1
        view.updateUIViewController(navigation, context: context)
        test.check(navigation.view.isHidden, "dismantled adapter cannot revive after same-account round trip")
    }
}

@MainActor private final class Checks {
    private(set) var count = 0
    func check(_ value: Bool, _ title: String) {
        count += 1
        if !value { fatalError("FAILED: \(title)") }
    }
}
