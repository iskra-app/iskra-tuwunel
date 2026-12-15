// End-to-end client test for the Matrix Rust SDK version used by Iskra.
// The Rust fixture starts a new process for each phase. Session data travels
// only over its private pipes. Only the encrypted stores persist between them.
import Darwin
import Foundation
import MatrixRustSDK
import os

private enum Check: Int32, Error {
    case setup = 10, discovery, login, roomCreation, invite, join, subscription
    case members, encryption, send, wire, decryption, restoration, identity, catchup
    case enable, backup, metadata, sessions, previous, before, recover, verified
}

// The multi-process SDK requires a session delegate. Never address a real
// Keychain service from a test, including while refreshing a session.
private final class MemorySession: ClientSessionDelegate {
    private let current = OSAllocatedUnfairLock<Session?>(initialState: nil)

    func retrieveSessionFromKeychain(userId: String) throws -> Session {
        guard let session = current.withLock({ $0 }), session.userId == userId
        else { throw Check.identity }
        return session
    }

    func saveSessionInKeychain(session: Session) {
        current.withLock { $0 = session }
    }
}

private struct SavedDevice: Codable {
    let user: String
    let device: String
    let access: String
    let refresh: String?

    init(_ client: Client) throws {
        let session = try client.session()
        user = session.userId
        device = session.deviceId
        access = session.accessToken
        refresh = session.refreshToken
    }
}

private struct Checkpoint: Codable {
    let alice: SavedDevice
    let bob: SavedDevice
    let room: String
    let event: String
    let text: String
    let offline: String
    let passphrase: String
    let password: String
}

// No access token, signing material or old store passphrase crosses into
// the third process. Both previous devices have signed out by then.
private struct Recovery: Codable {
    let password: String
    let recoveryKey: String
    let version: String
    let user: String
    let oldDevice: String
    let sender: String
    let room: String
    let event: String
    let text: String
}

private struct Device {
    let client: Client
    let sync: SyncService

    static func connect(
        _ name: String, to base: String, passphrase: String,
        password: String? = nil, saved: SavedDevice? = nil
    ) async throws -> Device {
        let directory = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
            .appendingPathComponent(name)
        let cache = directory.appendingPathComponent(saved == nil ? "live" : "restored")
        try FileManager.default.createDirectory(at: cache, withIntermediateDirectories: true)
        let store = SqliteStoreBuilder(dataPath: directory.path, cachePath: cache.path)
            .passphrase(passphrase: passphrase)
        let sessions = MemorySession()
        let client: Client
        do {
            client = try await ClientBuilder()
                .homeserverUrl(url: base)
                .sqliteStore(config: store)
                .setSessionDelegate(sessionDelegate: sessions)
                .autoEnableBackups(autoEnableBackups: true)
                .autoEnableCrossSigning(autoEnableCrossSigning: true)
                .crossProcessLockConfig(crossProcessLockConfig:
                    .multiProcess(holderName: "sdk-test-\(getpid())-\(name)"))
                .slidingSyncVersionBuilder(versionBuilder: .discoverNative)
                .build()
        } catch { throw Check.discovery }

        if let saved {
            let session = Session(accessToken: saved.access, refreshToken: saved.refresh,
                userId: saved.user, deviceId: saved.device, homeserverUrl: base,
                oauthData: nil, slidingSyncVersion: .native)
            sessions.saveSessionInKeychain(session: session)
            do { try await client.restoreSession(session: session) }
            catch { throw Check.restoration }
            guard try client.userId() == saved.user, try client.deviceId() == saved.device else {
                throw Check.identity
            }
        } else if let password {
            do {
                try await client.login(username: name, password: password,
                    initialDeviceName: "Matrix SDK fixture", deviceId: nil)
            } catch { throw Check.login }
        } else { throw Check.setup }

        sessions.saveSessionInKeychain(session: try client.session())
        guard client.slidingSyncVersion() == .native else { throw Check.discovery }
        await client.encryption().waitForE2eeInitializationTasks()
        let service = try await client.syncService().withOfflineMode().withSharePos(enable: true).finish()
        await service.start()
        return Device(client: client, sync: service)
    }

    func room(_ id: String, membership: Membership) async throws -> Room {
        let deadline = ContinuousClock.now.advanced(by: .seconds(20))
        repeat {
            if let room = try client.getRoom(roomId: id), room.membership() == membership {
                return room
            }
            try await Task.sleep(for: .milliseconds(100))
        } while ContinuousClock.now < deadline
        throw membership == .invited ? Check.invite : Check.join
    }

    func ready(_ id: String) async throws -> Room {
        let room = try await room(id, membership: .joined)
        do { try await sync.roomListService().subscribeToRooms(roomIds: [id]) }
        catch { throw Check.subscription }
        let deadline = ContinuousClock.now.advanced(by: .seconds(20))
        repeat {
            if room.joinedMembersCount() == 2, await room.isEncrypted() {
                return room
            }
            try await Task.sleep(for: .milliseconds(100))
        } while ContinuousClock.now < deadline
        throw room.joinedMembersCount() == 2 ? Check.encryption : Check.members
    }
}

// Read the raw server event separately. A successful local echo would not
// prove that the server received ciphertext or that the peer could decrypt it.
private func send(
    _ text: String, from device: Device, room: Room, base: String, excluding previous: String? = nil
) async throws -> String {
    let timeline = try await room.timeline()
    let handle = try await timeline.send(msg: messageEventContentFromMarkdown(md: text))
    defer { withExtendedLifetime((handle, timeline)) {} }
    let sender = try device.client.session()
    guard let escaped = room.id().addingPercentEncoding(withAllowedCharacters: .alphanumerics),
          let url = URL(string: "\(base)/_matrix/client/v3/rooms/\(escaped)/messages?dir=b&limit=20")
    else { throw Check.wire }
    var request = URLRequest(url: url, timeoutInterval: 5)
    request.setValue("Bearer " + sender.accessToken, forHTTPHeaderField: "Authorization")
    let http = URLSession(configuration: .ephemeral)
    defer { http.invalidateAndCancel() }
    let deadline = ContinuousClock.now.advanced(by: .seconds(25))
    repeat {
        let (data, response) = try await http.data(for: request)
        guard (response as? HTTPURLResponse)?.statusCode == 200,
              data.range(of: Data(text.utf8)) == nil,
              let page = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let events = page["chunk"] as? [[String: Any]]
        else { throw Check.wire }
        for event in events where event["sender"] as? String == sender.userId {
            let type = event["type"] as? String
            if type == "m.room.message" { throw Check.wire }
            guard type == "m.room.encrypted" else { continue }
            guard let content = event["content"] as? [String: Any],
                  content["algorithm"] as? String == "m.megolm.v1.aes-sha2",
                  let ciphertext = content["ciphertext"] as? String, !ciphertext.isEmpty,
                  let id = event["event_id"] as? String
            else { throw Check.wire }
            if id != previous { return id }
        }
        try await Task.sleep(for: .milliseconds(150))
    } while ContinuousClock.now < deadline
    throw Check.send
}

private func read(_ event: String, in room: Room, sender: String, expected: String) async throws {
    let deadline = ContinuousClock.now.advanced(by: .seconds(25))
    repeat {
        let received = try await room.loadOrFetchEvent(eventId: event)
        guard received.senderId() == sender, received.eventId() == event else { throw Check.identity }
        if case .messageLike(.roomMessage(.text(let message), _)) = try received.content() {
            guard message.body == expected else { throw Check.decryption }
            return
        }
        try await Task.sleep(for: .milliseconds(200))
    } while ContinuousClock.now < deadline
    throw Check.decryption
}

private func start(_ password: String, base: String) async throws -> Checkpoint {
    let storeKey = UUID().uuidString + UUID().uuidString
    let alice = try await Device.connect("alice", to: base, passphrase: storeKey, password: password)
    let bob = try await Device.connect("bob", to: base, passphrase: storeKey, password: password)
    let request = CreateRoomParameters(name: "Temporary SDK test", isEncrypted: true,
        visibility: .private, preset: .privateChat, invite: [try bob.client.userId()])
    let id: String
    do { id = try await alice.client.createRoom(request: request) }
    catch { throw Check.roomCreation }
    let invite = try await bob.room(id, membership: .invited)
    try await invite.join()
    let owner = try await alice.ready(id)
    let peer = try await bob.ready(id)
    let text = UUID().uuidString
    let event = try await send(text, from: alice, room: owner, base: base)
    try await read(event, in: peer, sender: alice.client.userId(), expected: text)
    await bob.sync.stop()
    let offline = UUID().uuidString
    _ = try await send(offline, from: alice, room: owner, base: base, excluding: event)
    await alice.sync.stop()
    return try Checkpoint(alice: SavedDevice(alice.client), bob: SavedDevice(bob.client),
        room: id, event: event, text: text, offline: offline, passphrase: storeKey, password: password)
}

// Require the SDK's own sync projection to pick up a message sent while
// Bob was stopped. An explicit event fetch could conceal a missed update.
private func catchUp(_ state: Checkpoint, in room: Room) async throws {
    let deadline = ContinuousClock.now.advanced(by: .seconds(25))
    repeat {
        if case .remote(_, let sender, false, _, .msgLike(let content)) = await room.latestEvent(),
           sender == state.alice.user, case .message(let message) = content.kind,
           message.body == state.offline {
            return
        }
        try await Task.sleep(for: .milliseconds(150))
    } while ContinuousClock.now < deadline
    throw Check.catchup
}

private final class RecoveryProgress: EnableRecoveryProgressListener {
    func onUpdate(status: EnableRecoveryProgress) {}
}

private func backupVersion(_ device: Device, room: String, base: String) async throws -> String {
    let http = URLSession(configuration: .ephemeral)
    defer { http.invalidateAndCancel() }
    let session = try device.client.session()
    func get(_ path: String) async throws -> [String: Any] {
        guard let url = URL(string: "\(base)/_matrix/client/v3/room_keys/\(path)")
        else { throw Check.backup }
        var request = URLRequest(url: url, timeoutInterval: 5)
        request.setValue("Bearer " + session.accessToken, forHTTPHeaderField: "Authorization")
        let (data, response) = try await http.data(for: request)
        guard (response as? HTTPURLResponse)?.statusCode == 200,
              let value = try JSONSerialization.jsonObject(with: data) as? [String: Any]
        else { throw Check.backup }
        return value
    }
    let metadata = try await get("version")
    guard metadata["algorithm"] as? String == "m.megolm_backup.v1.curve25519-aes-sha2",
          let count = metadata["count"] as? Int, count > 0,
          let etag = metadata["etag"] as? String, !etag.isEmpty,
          let version = metadata["version"] as? String, !version.isEmpty,
          let escaped = room.addingPercentEncoding(withAllowedCharacters: .alphanumerics),
          let encoded = version.addingPercentEncoding(withAllowedCharacters: .alphanumerics)
    else { throw Check.metadata }
    let result = try await get("keys/\(escaped)?version=\(encoded)")
    guard let sessions = result["sessions"] as? [String: [String: Any]], !sessions.isEmpty,
          sessions.values.allSatisfy({ entry in
              guard let data = entry["session_data"] as? [String: String] else { return false }
              return ["ciphertext", "ephemeral", "mac"].allSatisfy { data[$0]?.isEmpty == false }
          })
    else { throw Check.sessions }
    return version
}

private func resume(_ state: Checkpoint, base: String) async throws -> Recovery {
    let alice = try await Device.connect("alice", to: base, passphrase: state.passphrase, saved: state.alice)
    let bob = try await Device.connect("bob", to: base, passphrase: state.passphrase, saved: state.bob)
    let owner = try await alice.ready(state.room)
    let peer = try await bob.ready(state.room)
    try await catchUp(state, in: peer)
    try await read(state.event, in: peer, sender: state.alice.user, expected: state.text)
    let text = UUID().uuidString
    let event = try await send(text, from: bob, room: peer, base: base)
    try await read(event, in: owner, sender: state.bob.user, expected: text)
    let crypto = bob.client.encryption()
    let recovery: String
    do {
        recovery = try await crypto.enableRecovery(waitForBackupsToUpload: true,
            passphrase: nil, progressListener: RecoveryProgress())
        try await crypto.waitForBackupUploadSteadyState(progressListener: nil)
    } catch { throw Check.enable }
    guard !recovery.isEmpty, crypto.recoveryState() == .enabled, crypto.backupState() == .enabled
    else { throw Check.enable }
    let version = try await backupVersion(bob, room: state.room, base: base)
    await bob.sync.stop()
    await alice.sync.stop()
    try await bob.client.logout()
    try await alice.client.logout()
    return Recovery(password: state.password, recoveryKey: recovery, version: version,
        user: state.bob.user, oldDevice: state.bob.device, sender: state.alice.user,
        room: state.room, event: state.event, text: state.text)
}

private func recover(_ state: Recovery, base: String) async throws {
    let replacement = try await Device.connect("bob", to: base, passphrase: UUID().uuidString,
        password: state.password)
    let room = try await replacement.ready(state.room)
    let crypto = replacement.client.encryption()
    guard try replacement.client.userId() == state.user,
          try replacement.client.deviceId() != state.oldDevice
    else { throw Check.identity }
    guard try await crypto.backupExistsOnServer(), crypto.recoveryState() != .enabled,
          try await backupVersion(replacement, room: state.room, base: base) == state.version
    else { throw Check.previous }
    let before = try await room.loadOrFetchEvent(eventId: state.event)
    guard case .messageLike(.roomEncrypted) = try before.content() else { throw Check.before }
    do { try await crypto.recover(recoveryKey: state.recoveryKey) }
    catch { throw Check.recover }
    let deadline = ContinuousClock.now.advanced(by: .seconds(15))
    while crypto.recoveryState() != .enabled || crypto.verificationState() != .verified {
        guard ContinuousClock.now < deadline else { throw Check.verified }
        try await Task.sleep(for: .milliseconds(100))
    }
    try await read(state.event, in: room, sender: state.sender, expected: state.text)
    await replacement.sync.stop()
    try await replacement.client.logout()
}

@main
private enum SDKTest {
    static func main() async {
        var info = stat()
        guard CommandLine.arguments.count == 3,
              let port = UInt16(CommandLine.arguments[2]), port > 0,
              fstat(STDOUT_FILENO, &info) == 0,
              (info.st_mode & S_IFMT) == S_IFIFO
        else { exit(Check.setup.rawValue) }
        let base = "http://127.0.0.1:\(port)"
        do {
            let input = FileHandle.standardInput.readDataToEndOfFile()
            switch CommandLine.arguments[1] {
            case "start":
                guard let password = String(data: input, encoding: .utf8), !password.isEmpty
                else { throw Check.setup }
                let state = try await start(password, base: base)
                FileHandle.standardOutput.write(try JSONEncoder().encode(state))
            case "resume":
                let state = try await resume(JSONDecoder().decode(Checkpoint.self, from: input), base: base)
                FileHandle.standardOutput.write(try JSONEncoder().encode(state))
            case "recover":
                try await recover(JSONDecoder().decode(Recovery.self, from: input), base: base)
            default:
                throw Check.setup
            }
        } catch let reason as Check {
            exit(reason.rawValue)
        } catch {
            // SDK errors can include the request, event or local paths.
            exit(Check.setup.rawValue)
        }
    }
}
