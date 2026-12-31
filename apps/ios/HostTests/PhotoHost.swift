#if PHOTO_HOST_TESTS
import Foundation

// Pure model tests never call Rust or render emoji. Any accidental bridge call fails immediately.
func pigeon_ask(_ pointer: UnsafePointer<UInt8>, _ length: Int) -> UnsafeMutablePointer<CChar>? {
    fatalError("Photo host tests must not call the engine")
}
func pigeon_free(_ pointer: UnsafeMutablePointer<CChar>) {
    fatalError("Photo host tests must not call the engine")
}
enum DrawnFace {
    static func alone(_ value: String) -> Bool { false }
}
#endif
