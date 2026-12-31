/// Low Data Mode applies to the current network, including Wi-Fi.
enum DataSaver {
    static func sparing(chosen: Bool, expensive: Bool, constrained: Bool) -> Bool {
        constrained || (chosen && expensive)
    }
}
