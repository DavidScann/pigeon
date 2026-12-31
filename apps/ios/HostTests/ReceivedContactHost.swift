import Foundation

// In-memory Apple surface substitutes. These cannot fetch contacts, save contacts, or launch UI.
let CNLabelOther = "other"

class CNContact {}
final class CNMutableContact: CNContact {
    var givenName = ""
    var phoneNumbers: [CNLabeledValue<CNPhoneNumber>] = []
    var emailAddresses: [CNLabeledValue<NSString>] = []
}

struct CNLabeledValue<Value> {
    let label: String?
    let value: Value
}

final class CNPhoneNumber {
    let stringValue: String
    init(stringValue: String) { self.stringValue = stringValue }
}

@MainActor protocol CNContactViewControllerDelegate: AnyObject {
    func contactViewController(_ viewController: CNContactViewController, didCompleteWith contact: CNContact?)
}

@MainActor final class UIView {
    var isHidden = false
    var isUserInteractionEnabled = true
    private(set) var endedEditing = false
    func endEditing(_ force: Bool) { endedEditing = force }
}

@MainActor class UIViewController {
    let view = UIView()
    var isModalInPresentation = false
    var presentedViewController: UIViewController?
    private(set) var dismissals = 0
    func dismiss(animated: Bool) { dismissals += 1 }
}

@MainActor final class UINavigationController: UIViewController {
    private(set) var viewControllers: [UIViewController] = []
    func setViewControllers(_ controllers: [UIViewController], animated: Bool) { viewControllers = controllers }
}

@MainActor final class CNContactViewController: UIViewController {
    private(set) static var creations = 0
    let contact: CNContact?
    var allowsEditing = false
    var allowsActions = true
    weak var delegate: CNContactViewControllerDelegate?
    init(forNewContact contact: CNContact?) { self.contact = contact; Self.creations += 1 }
}

@MainActor final class UIApplication {
    enum State { case active, inactive, background }
    static let shared = UIApplication()
    var applicationState = State.active
    var isProtectedDataAvailable = true
    static let willResignActiveNotification = Notification.Name("received-contact-test-inactive")
    static let didEnterBackgroundNotification = Notification.Name("received-contact-test-background")
    static let protectedDataWillBecomeUnavailableNotification = Notification.Name("received-contact-test-protected")
}

@MainActor final class Model {
    var account: String? = "synthetic-a"
    var accountGeneration = 4
    var hidden = false
    var accountBusy = false
}

struct ReceivedContactRepresentableContext<Representable: UIViewControllerRepresentable> {
    let coordinator: Representable.Coordinator
}

@MainActor protocol UIViewControllerRepresentable {
    associatedtype Coordinator
    associatedtype UIViewControllerType: UIViewController
    typealias Context = ReceivedContactRepresentableContext<Self>
    func makeCoordinator() -> Coordinator
    func makeUIViewController(context: Context) -> UIViewControllerType
    func updateUIViewController(_ controller: UIViewControllerType, context: Context)
    static func dismantleUIViewController(_ controller: UIViewControllerType, coordinator: Coordinator)
}
