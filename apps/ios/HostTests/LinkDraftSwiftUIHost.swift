// Minimal declarations for compiling the actual Outbox.swift on Linux. No UI or app code is replaced on iOS.
@_exported import Foundation

public protocol ObservableObject: AnyObject {}

@propertyWrapper public struct Published<Value> {
    public var wrappedValue: Value
    public init(wrappedValue: Value) { self.wrappedValue = wrappedValue }
}
