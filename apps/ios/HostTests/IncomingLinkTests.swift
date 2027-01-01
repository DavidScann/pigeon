import Foundation

@main struct IncomingLinkTests {
    @MainActor private static var checks = 0

    @MainActor private static func check(_ condition: @autoclosure () -> Bool, _ label: String) {
        precondition(condition(), label)
        checks += 1
    }

    @MainActor private static func accepted(_ text: String, _ destination: IncomingLink.Destination, _ web: String) {
        let result = IncomingLink.parse(text)
        check(result?.destination == destination, "Destination: \(text)")
        check(result?.web.absoluteString == web, "Canonical browser URL: \(text)")
        check(result?.web.scheme == "https" && result?.web.query == nil && result?.web.fragment == nil, "Safe fallback: \(text)")
    }

    @MainActor private static func parser() {
        let short = ["m.me", "www.m.me"]
        let messenger = ["messenger.com", "www.messenger.com"]
        let facebook = ["facebook.com", "www.facebook.com", "m.facebook.com"]
        for scheme in ["http", "https"] {
            for host in short + messenger + facebook {
                let path = short.contains(host) ? "/" : messenger.contains(host) ? "/t/" : "/messages/t/"
                let web = short.contains(host) ? "https://m.me/" : messenger.contains(host) ? "https://www.messenger.com/t/" : "https://www.facebook.com/messages/t/"
                for suffix in ["", "/", "?text=hello&send=1&account=other&confirm=1", "#join=1", "/?ref=raw#x"] {
                    accepted("\(scheme)://\(host)\(path)1234567\(suffix)", .thread("1234567"), web + "1234567")
                    accepted("\(scheme)://\(host)\(path)Sample.Page\(suffix)", short.contains(host) ? .username("Sample.Page") : .web, web + "Sample.Page")
                }
            }
            for host in short + messenger {
                for suffix in ["", "/", "?join=1&send=1#confirm=1"] {
                    accepted("\(scheme)://\(host)/j/AbCd_-12\(suffix)", .invite("AbCd_-12"), (short.contains(host) ? "https://m.me/j/" : "https://www.messenger.com/j/") + "AbCd_-12")
                }
            }
            for host in messenger {
                for path in ["", "/", "/t", "/t/"] { accepted("\(scheme)://\(host)\(path)?send=1#text=bad", .place(.chats), "https://www.facebook.com/messages/") }
            }
            for host in facebook {
                for path in ["/messages", "/messages/", "/messages/t", "/messages/t/"] { accepted("\(scheme)://\(host)\(path)", .place(.chats), "https://www.facebook.com/messages/") }
            }
        }
        for scheme in ["fb-messenger", "fb-messenger-sametask"] {
            for host in ["user", "user-thread", "thread", "groupthreadfbid"] {
                for suffix in ["", "/", "?text=bad&send=1#account=other"] {
                    accepted("\(scheme)://\(host)/1234567\(suffix)", .thread("1234567"), "https://www.facebook.com/messages/t/1234567")
                    accepted("\(scheme)://\(host)/sample.page\(suffix)", .web, "https://www.facebook.com/messages/t/sample.page")
                }
            }
            let places: [(String, IncomingLink.Place)] = [("", .chats), ("threads", .chats), ("compose", .compose), ("messagerequests", .requests), ("settings", .settings)]
            for (host, place) in places {
                for suffix in ["", "/", "?text=hello&send=1&join=1#account=other"] {
                    accepted("\(scheme)://\(host)\(suffix)", .place(place), "https://www.facebook.com/messages/")
                }
            }
        }
        accepted("https://m.me/000123", .thread("000123"), "https://m.me/000123")
        accepted("https://m.me/12345678901234567890", .thread("12345678901234567890"), "https://m.me/12345678901234567890")
        accepted("https://m.me/j", .username("j"), "https://m.me/j")
        accepted("https://m.me/j/abcd", .invite("abcd"), "https://m.me/j/abcd")
        let longest = String(repeating: "a", count: 64)
        accepted("https://www.m.me/j/" + longest, .invite(longest), "https://m.me/j/" + longest)
        accepted("https://m.me/" + longest, .username(longest), "https://m.me/" + longest)
        accepted("https://m.me/A..0.", .username("A..0."), "https://m.me/A..0.")

        let refused: [String?] = [nil, "", "m.me/1234567", "https:m.me/1234567",
            "HTTPS://m.me/1234567", "Https://m.me/1234567", "https://M.me/1234567",
            "intent://m.me/1234567", "content://m.me/1234567", "file://m.me/1234567", "javascript://m.me/1234567",
            "https://m.me.example.org/1234567", "https://example.org/m.me/1234567", "https://m.me@example.org/1234567",
            "https://user@m.me/1234567", "https://user:password@m.me/1234567", "https://m.me:443/1234567",
            "https://m.me:80/1234567", "https://m.me./1234567", "https://m.me\\@example.org/1234567",
            "https://facebooK.com/messages/t/1234567", "https://ｍ.me/1234567", "https://%6d.me/1234567",
            "https://m.me", "https://m.me/", "https://m.me//1234567", "https://m.me/1234567//",
            "https://m.me/1234567/extra", "https://m.me/..", "https://m.me/../1234567", "https://m.me/./1234567",
            "https://m.me/%31%32", "https://m.me/%2e%2e/1234567", "https://m.me/a%2fb", "https://m.me/a%5cb",
            "https://m.me/a b", "https://m.me/a\nb", "https://m.me/a\rb", "https://m.me/a\tb", "https://m.me/a\0b",
            "https://m.me/١٢", "https://m.me/123456789012345678901", "https://m.me/.sample", "https://m.me/sample_name",
            "https://m.me/sample-name", "https://m.me/é", "https://m.me/a\u{200b}", "https://m.me/a\u{202e}",
            "https://m.me/j/abc", "https://m.me/j/", "https://m.me/j//abcd", "https://m.me/j/abcd//",
            "https://m.me/j/abcd/more", "https://m.me/j/ab%63d", "https://m.me/j/ab cd", "https://m.me/j/ab.cd",
            "https://m.me/j/abcé", "https://m.me/J/AbCd1234", "https://facebook.com/j/AbCd1234",
            "fb-messenger://thread/j/AbCd1234", "https://m.me.example.org/j/AbCd1234",
            "https://messenger.com/1234567", "https://messenger.com/e2ee/t/1234567", "https://messenger.com/t//1234567",
            "https://messenger.com/t/sample/more", "https://notfacebook.com/messages/t/1234567", "https://evil.m.me/1234567",
            "https://notmessenger.com/t/1234567", "https://facebook.com/1234567", "https://facebook.com/messages/1234567",
            "https://facebook.com/messages/t/../1234567", "https://facebook.com/messages/requests", "https://facebook.com/",
            "fb-messenger://compose/1234567", "fb-messenger://settings/montage", "fb-messenger://1234567",
            "fb-messenger://share?link=x", "fb-messenger-secure://settings", "fb-messenger://user:443/1234567",
            "fb-messenger://user@thread/1234567", "fb-messenger://THREAD/1234567", "fb-messenger://thread/",
            " https://m.me/1234567", "https://m.me/1234567 ", "https://m.me/" + longest + "a", "https://m.me/j/" + longest + "a"]
        for text in refused { check(IncomingLink.parse(text) == nil, "Refused \(String(describing: text))") }
        let prefix = "https://m.me/1234567?"
        let limited = prefix + String(repeating: "x", count: IncomingLink.maxLength - prefix.utf16.count)
        accepted(limited, .thread("1234567"), "https://m.me/1234567")
        check(IncomingLink.parse(limited + "x") == nil, "Input length includes ignored query")
        let emojiQuery = prefix + String(repeating: "🙂", count: (IncomingLink.maxLength - prefix.utf16.count) / 2 + 1)
        check(IncomingLink.parse(emojiQuery) == nil, "UTF-16 limit matches Android")
        accepted("https://m.me/sample?🙂https://other.invalid/#send=1", .username("sample"), "https://m.me/sample")
        accepted("https://m.me/sample#fragment?join=1", .username("sample"), "https://m.me/sample")

        for text in ["m.me/sample.page", "www.m.me/sample.page", " https://m.me/sample.page\n"] {
            check(IncomingLink.typed(text)?.destination == .username("sample.page"), "Typed short link \(text)")
        }
        check(IncomingLink.typed("messenger.com")?.destination == .place(.chats), "Typed home")
        check(IncomingLink.typed("fb-messenger://compose?text=bad")?.destination == .place(.compose), "Typed scheme")
        check(IncomingLink.typed("m.me/sample.page?ref=https://other.invalid/#send=1")?.destination == .username("sample.page"), "Nested query URL cannot change typed scheme detection")
        for path in ["/j/\u{301}abcd", "/t/\u{301}1234567", "/messages/t/\u{301}1234567"] {
            for host in short + messenger + facebook { check(IncomingLink.parse("https://" + host + path) == nil, "Combining mark cannot hide in a path prefix") }
        }
        for text in ["M.me/sample", "HTTPS://m.me/sample", "example.invalid/sample", "m.me/a/b", "m.me/%31", "m.me@example.invalid/sample"] {
            check(IncomingLink.typed(text) == nil, "Typed rejection \(text)")
        }
    }

    @MainActor private static func routing() async {
        UIApplication.shared.opened = []
        let model = Model(), saved = Spot(id: "1234567")
        model.spots[saved.id] = saved
        check(model.follow(URL(string: "fb-messenger://groupthreadfbid/1234567?send=1")!), "Handle numeric URL")
        await model.incomingLinkTask?.value
        check(model.shown == [saved], "Open saved numeric chat")
        check(model.lookups == [.init(operation: "spot", value: saved.id)], "Saved chat does not resolve a person")
        check(UIApplication.shared.opened.isEmpty, "Saved chat stays in app")

        let person = Model()
        person.spots["88"] = Spot(id: "88")
        person.answers["chat_with"] = ["thread": "88"]
        check(person.follow(URL(string: "https://www.facebook.com/messages/t/77?text=bad")!), "Handle Facebook numeric")
        await person.incomingLinkTask?.value
        check(person.shown == [Spot(id: "88")], "A known person can resolve to a saved thread")
        check(person.lookups.map(\.operation) == ["spot", "chat_with", "spot"], "Only saved lookups")
        check(person.lookups[1].value == "77", "Only number reaches bridge")

        let username = Model()
        username.answers["username_chat"] = ["thread": "88"]
        username.spots["88"] = Spot(id: "88")
        check(username.follow(URL(string: "https://www.m.me/Sample.Page?send=1&account=other#join")!), "Handle username")
        await username.incomingLinkTask?.value
        check(username.shown == [Spot(id: "88")], "Only short username resolves locally")
        check(username.lookups.first == .init(operation: "username_chat", value: "Sample.Page"), "No query passed to bridge")

        for text in ["https://messenger.com/t/Sample.Page?text=bad#send=1", "fb-messenger://user/Sample.Page?send=1"] {
            let fallback = Model()
            check(fallback.follow(URL(string: text)!), "Handle browser-only username")
            await fallback.incomingLinkTask?.value
            check(fallback.lookups.isEmpty, "No guessed username outside m.me")
            check(UIApplication.shared.opened.last == IncomingLink.parse(text)?.web, "Only canonical URL opened")
        }
        let missing = Model()
        check(missing.follow(URL(string: "fb-messenger-sametask://thread/77?text=bad&send=1#secret")!), "Handle missing custom-scheme chat")
        await missing.incomingLinkTask?.value
        check(UIApplication.shared.opened.last?.absoluteString == "https://www.facebook.com/messages/t/77", "Missing chat uses canonical HTTPS fallback")
        let unresolved = Model()
        unresolved.answers["username_chat"] = ["thread": "88"]
        check(unresolved.follow(URL(string: "https://m.me/Sample.Page?send=1")!), "Handle absent resolved thread")
        await unresolved.incomingLinkTask?.value
        check(UIApplication.shared.opened.last?.absoluteString == "https://m.me/Sample.Page", "Missing resolved chat also falls back")

        for (place, tab, path, menu, compose) in [
            (IncomingLink.Place.chats, 0, [Page](), [Page](), false),
            (.compose, 0, [], [], true), (.requests, 0, [.list(.requests)], [], false),
            (.settings, 1, [], [.settings], false)
        ] {
            let screen = Model()
            screen.path = [.chat(saved)]
            screen.menu = [.settings]
            screen.invited = Invite(id: "old_hash")
            screen.recipient = Person(id: "old_person")
            let host: String
            switch place { case .chats: host = "threads"; case .compose: host = "compose"; case .requests: host = "messagerequests"; case .settings: host = "settings" }
            check(screen.follow(URL(string: "fb-messenger://" + host + "?text=bad&account=other")!), "Handle place")
            check(screen.tab == tab && screen.path == path && screen.menu == menu && screen.incomingCompose == compose, "Navigate to exact place \(place)")
            check(screen.invited == nil && screen.recipient == nil && screen.lookups.isEmpty, "Place carries no recipient or mutation")
        }

        let invite = Model()
        invite.incomingCompose = true
        check(invite.follow(URL(string: "https://www.m.me/j/AbCd_-12?join=1&send=1#confirm")!), "Handle invite")
        check(invite.invited == Invite(id: "AbCd_-12"), "Invite opens confirmation")
        check(invite.lookups.isEmpty && !invite.incomingCompose, "Opening invite cannot join or send")
        invite.given = try! IncomingShare(text: "Review", generation: invite.accountGeneration)
        let importTask = Task { try IncomingShare(text: "Import", generation: invite.accountGeneration) }
        invite.shareImport = importTask
        invite.hidden = true
        check(invite.given == nil && invite.shareImport == nil && importTask.isCancelled, "Lock cancels imports and retires the current share")
        check(invite.invited == nil, "Lock retires invitation")

        let opened = UIApplication.shared.opened.count
        for blocked in 0..<3 {
            let paused = Model()
            if blocked == 0 { paused.hidden = true }
            if blocked == 1 { paused.accountBusy = true }
            if blocked == 2 { paused.account = nil }
            for text in ["https://m.me/1234567?send=1", "https://m.me/j/AbCd_-12", "fb-messenger://compose", "https://messenger.com/t/unknown?send=1"] {
                check(paused.follow(URL(string: text)!), "Known blocked links are consumed")
            }
            check(paused.lookups.isEmpty && paused.path.isEmpty && paused.menu.isEmpty && !paused.incomingCompose && paused.invited == nil, "Blocked links have no effects")
        }
        check(UIApplication.shared.opened.count == opened, "Blocked links do not escape to system")
        for text in ["https://m.me/%31%32", "https://m.me/1234567/more", "https://user@m.me/1234567", "https://M.me/1234567", "https://m.me:443/1234567", "https://example.invalid/"] {
            check(!Model().follow(URL(string: text)!), "URL entry point preserves rejection \(text)")
        }

        // At every suspension point, late replies must not navigate or open a browser.
        for stage in ["direct", "person", "username", "resolved"] {
            for change in ["account", "roundtrip", "busy", "lock", "lock-unlock", "cancel"] {
                let stale = Model(), gate = IncomingLinkPause()
                stale.answers["chat_with"] = ["thread": "88"]
                stale.answers["username_chat"] = ["thread": "88"]
                stale.spots["88"] = Spot(id: "88")
                if stage == "direct" { stale.spots["77"] = Spot(id: "77") }
                if stage == "person" || stage == "username" {
                    stale.beforeAsk = { _ in await gate.pause() }
                } else {
                    stale.beforeSpot = { thread in if stage == "direct" || thread == "88" { await gate.pause() } }
                }
                let url = stage == "username" || stage == "resolved" ? "https://m.me/Sample.Page?send=1" : "https://facebook.com/messages/t/77?send=1"
                check(stale.follow(URL(string: url)!), "Start delayed lookup")
                let task = stale.incomingLinkTask!
                await gate.started()
                switch change {
                case "account": stale.accountGeneration += 1; stale.account = "new-owner"
                case "roundtrip": stale.accountGeneration += 2
                case "busy": stale.accountBusy = true
                case "lock": stale.hidden = true
                case "lock-unlock": stale.hidden = true; stale.hidden = false
                default: task.cancel()
                }
                gate.release()
                await task.value
                check(stale.shown.isEmpty && UIApplication.shared.opened.count == opened, "No stale effect after \(stage)/\(change)")
            }
        }
        let superseded = Model(), gate = IncomingLinkPause()
        superseded.spots["77"] = Spot(id: "77")
        superseded.beforeSpot = { _ in await gate.pause() }
        _ = superseded.follow(URL(string: "https://m.me/77")!)
        let old = superseded.incomingLinkTask!
        await gate.started()
        _ = superseded.follow(URL(string: "fb-messenger://settings")!)
        gate.release()
        await old.value
        check(superseded.shown.isEmpty && superseded.tab == 1 && superseded.menu == [.settings], "New link supersedes pending navigation")

        let cancelled = Model()
        let task = Task { @MainActor in
            withUnsafeCurrentTask { $0?.cancel() }
            check(cancelled.follow(URL(string: "fb-messenger://compose")!), "Cancelled recognized link is consumed")
        }
        await task.value
        check(!cancelled.incomingCompose && cancelled.lookups.isEmpty, "Cancelled caller has no route effect")
    }
    @MainActor private static func invites() async {
        let initial = Model()
        initial.answers["joined"] = ["thread": "88"]
        initial.spots["88"] = Spot(id: "88")
        let joined = IncomingLinkInviteHost(initial)
        await joined.showJoined()
        check(joined.dismissed && initial.shown == [Spot(id: "88")], "Already joined invite opens saved group")
        check(initial.lookups.map(\.operation) == ["joined", "spot"], "Invite lookup sends no mutation")
        let screen = IncomingLinkInviteHost(Model())
        await screen.showJoined()
        check(!screen.dismissed && !screen.over && screen.model.lookups.map(\.operation) == ["joined"], "Unjoined invite waits for explicit consent")

        for blocked in ["account", "busy", "hidden", "cancel"] {
            let model = Model(), active = IncomingLinkInviteHost(Model())
            let host = IncomingLinkInviteHost(model)
            host.generation = model.accountGeneration
            if blocked == "account" { model.accountGeneration += 1 }
            if blocked == "busy" { model.accountBusy = true }
            if blocked == "hidden" { model.hidden = true }
            let task = Task { @MainActor in
                if blocked == "cancel" { withUnsafeCurrentTask { $0?.cancel() } }
                await host.join()
            }
            await task.value
            check(model.lookups.isEmpty && !host.over, "Blocked consent cannot submit \(blocked)")
            check(!active.current, "Invite has no authority before its account is captured")
        }
        let offline = Model()
        offline.online = false
        let offlineHost = IncomingLinkInviteHost(offline)
        offlineHost.generation = offline.accountGeneration
        await offlineHost.join()
        check(offline.lookups.isEmpty && !offlineHost.over && offlineHost.joining == nil, "Offline consent does not submit and can be retried")
        offline.online = true
        offline.sendingAllowed = false
        await offlineHost.join()
        check(offline.lookups.isEmpty && !offlineHost.over, "Disabled sending cannot submit an invite")

        let success = Model()
        success.answers["join"] = ["request": 42]
        success.answers["join_state"] = ["state": "done:88"]
        success.spots["88"] = Spot(id: "88")
        let successHost = IncomingLinkInviteHost(success)
        successHost.generation = success.accountGeneration
        await successHost.join()
        await successHost.join()
        check(successHost.dismissed && success.shown == [Spot(id: "88")] && success.reloads == 1, "Confirmed join opens saved group")
        check(success.lookups.filter { $0.operation == "join" }.count == 1 && successHost.over, "Consent submits at most once")

        let unknown = Model(), unconfirmed = IncomingLinkInviteHost(Model())
        let host = IncomingLinkInviteHost(unknown)
        host.generation = unknown.accountGeneration
        await host.join()
        await host.join()
        check(unknown.lookups.filter { $0.operation == "join" }.count == 1 && !host.said.isEmpty, "Lost join acknowledgement cannot be resubmitted")
        check(!unconfirmed.current, "Unopened invite stays inactive")

        for stage in ["joined", "spot", "join", "join_state", "reload", "show"] {
            for change in ["account", "busy", "hidden", "cancel"] {
                let model = Model(), gate = IncomingLinkPause()
                model.answers = ["joined": ["thread": "88"], "join": ["request": 42], "join_state": ["state": "done:88"]]
                model.spots["88"] = Spot(id: "88")
                if stage == "spot" || stage == "show" { model.beforeSpot = { _ in await gate.pause() } }
                else if stage == "reload" { model.beforeReload = { await gate.pause() } }
                else { model.beforeAsk = { operation in if operation == stage { await gate.pause() } } }
                let invite = IncomingLinkInviteHost(model)
                invite.generation = model.accountGeneration
                let task = Task { @MainActor in
                    if stage == "joined" || stage == "spot" { await invite.showJoined() }
                    else { await invite.join() }
                }
                await gate.started()
                switch change {
                case "account": model.accountGeneration += 2
                case "busy": model.accountBusy = true
                case "hidden": model.hidden = true
                default: task.cancel()
                }
                gate.release()
                await task.value
                check(!invite.dismissed && model.shown.isEmpty, "Invite rejects stale navigation \(stage)/\(change)")
                let operations = model.lookups.map(\.operation)
                if stage == "joined" { check(operations == ["joined"], "Retired joined read cannot fetch another chat") }
                if stage == "join" { check(operations == ["join"], "Retired join acknowledgement cannot poll new account") }
                if stage == "join_state" { check(model.reloads == 0, "Retired poll cannot reload another account") }
                if stage == "reload" { check(!operations.contains("spot"), "Retired reload cannot resolve chat") }
            }
        }
    }

    @MainActor static func main() async {
        parser()
        await routing()
        await invites()
        print("PASS \(checks) incoming link parser, routing and invite assertions")
    }
}
