#if SEARCH_HOST_TESTS && !canImport(Combine)
// Linux has no Combine. Keep only its storage surface; all tested behavior is production SearchData.
protocol ObservableObject: AnyObject {}
@propertyWrapper struct Published<Value> {
    var wrappedValue: Value
}
#endif
