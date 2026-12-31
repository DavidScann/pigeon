// Only the declarations imported by the production Outbox.swift; no app implementation is copied.
@_exported import Foundation
public protocol ObservableObject: AnyObject {}
@propertyWrapper public struct Published<Value> {
    public var wrappedValue: Value
    public init(wrappedValue: Value) { self.wrappedValue = wrappedValue }
}
