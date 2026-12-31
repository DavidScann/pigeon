import Contacts
import ContactsUI
import SwiftUI
import UIKit

/// Owns only a new-contact editor. ContactsUI handles its explicit Done and Cancel actions.
@MainActor final class ReceivedContactEditorController: NSObject, @preconcurrency CNContactViewControllerDelegate {
    let navigation = UINavigationController()
    private let presentation: ReceivedContact.Presentation
    private var allowed: () -> Bool
    private let finished: (UUID) -> Void
    private var editor: CNContactViewController?
    private let observations = ReceivedContactObservations()
    private var started = false, closed = false

    init(presentation: ReceivedContact.Presentation, allowed: @escaping () -> Bool, finished: @escaping (UUID) -> Void) {
        self.presentation = presentation
        self.allowed = allowed
        self.finished = finished
        super.init()
    }

    func start() {
        guard !started, !closed else { return }
        guard allowed() else { stop(); return }
        started = true
        let contact = CNMutableContact()
        // A received display name has no reliable given/family split. Keep it intact and editable.
        contact.givenName = presentation.contact.name
        contact.phoneNumbers = presentation.contact.phones.map {
            CNLabeledValue(label: CNLabelOther, value: CNPhoneNumber(stringValue: $0))
        }
        contact.emailAddresses = presentation.contact.emails.map {
            CNLabeledValue(label: CNLabelOther, value: $0 as NSString)
        }
        let editor = CNContactViewController(forNewContact: contact)
        editor.allowsEditing = true
        editor.allowsActions = false
        editor.delegate = self
        self.editor = editor
        navigation.isModalInPresentation = true
        navigation.setViewControllers([editor], animated: false)
        observe()
    }

    /// Stop exposing the form immediately; the owning SwiftUI binding dismisses the sheet.
    func refresh(allowed: @escaping () -> Bool) {
        self.allowed = allowed
        if !allowed() { stop() }
    }

    func contactViewController(_ viewController: CNContactViewController, didCompleteWith contact: CNContact?) {
        guard !closed, viewController === editor else { return }
        close()
    }

    func stop() {
        guard !closed else { return }
        closed = true
        editor?.delegate = nil
        navigation.view.endEditing(true)
        navigation.view.isHidden = true
        navigation.view.isUserInteractionEnabled = false
        navigation.presentedViewController?.dismiss(animated: false)
        navigation.setViewControllers([UIViewController()], animated: false)
        editor = nil
        observations.removeAll()
    }

    private func close() {
        guard !closed else { return }
        stop()
        finished(presentation.id)
    }

    private func observe() {
        // UIKit sends these on the main thread. Hide before another run-loop turn or app snapshot.
        for name in [UIApplication.willResignActiveNotification, UIApplication.didEnterBackgroundNotification,
                     UIApplication.protectedDataWillBecomeUnavailableNotification] {
            observations.tokens.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.close() }
            })
        }
    }
}

/// NotificationCenter allows removal from any thread, including a nonisolated deinitializer.
private final class ReceivedContactObservations {
    var tokens: [NSObjectProtocol] = []
    func removeAll() {
        tokens.forEach(NotificationCenter.default.removeObserver)
        tokens.removeAll()
    }
    deinit { removeAll() }
}

struct ReceivedContactEditor: UIViewControllerRepresentable {
    let presentation: ReceivedContact.Presentation
    let allowed: () -> Bool
    let finished: (UUID) -> Void

    func makeCoordinator() -> ReceivedContactEditorController {
        ReceivedContactEditorController(presentation: presentation, allowed: allowed, finished: finished)
    }

    func makeUIViewController(context: Context) -> UINavigationController {
        context.coordinator.start()
        return context.coordinator.navigation
    }

    func updateUIViewController(_ controller: UINavigationController, context: Context) {
        context.coordinator.refresh(allowed: allowed)
    }

    static func dismantleUIViewController(_ controller: UINavigationController, coordinator: ReceivedContactEditorController) {
        coordinator.stop()
    }
}

extension ReceivedContact.Scope {
    @MainActor static func current(_ model: Model, foreground: Bool) -> Self? {
        Self(account: model.account, generation: model.accountGeneration, unlocked: !model.hidden,
             foreground: foreground && UIApplication.shared.applicationState == .active,
             changingAccount: model.accountBusy, protectedDataAvailable: UIApplication.shared.isProtectedDataAvailable)
    }
}
