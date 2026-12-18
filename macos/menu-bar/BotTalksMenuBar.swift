import AppKit

final class BotTalksMenuBar: NSObject, NSApplicationDelegate {
    private var item: NSStatusItem?
    private var opener: Process?
    private var timer: Timer?
    private var checking = false
    private var displayedStatus: ServerStatus?
    private struct MobilePresence: Decodable { let connected: Bool }
    private enum ServerStatus: Equatable {
        case unavailable
        case running(phoneConnected: Bool)
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        let statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        statusItem.autosaveName = "bottalks-window"
        if let button = statusItem.button {
            button.target = self
            button.action = #selector(openChat)
        }
        item = statusItem
        showStatus(.unavailable)
        refreshConnection()
        timer = Timer.scheduledTimer(withTimeInterval: 5, repeats: true) { [weak self] _ in self?.refreshConnection() }

        if CommandLine.arguments.contains("--open-at-login") {
            openChat()
        }
    }

    private func showStatus(_ status: ServerStatus) {
        guard displayedStatus != status, let button = item?.button else { return }
        displayedStatus = status
        let dot = NSMutableAttributedString(string: "●", attributes: [
            .foregroundColor: status == .unavailable ? NSColor.secondaryLabelColor : NSColor.systemGreen,
            .font: NSFont.systemFont(ofSize: 12, weight: .semibold),
        ])
        dot.append(NSAttributedString(string: " 봇톡스", attributes: [.font: NSFont.menuBarFont(ofSize: 0)]))
        button.attributedTitle = dot
        let state: String
        switch status {
        case .unavailable: state = "봇톡스 서버 연결 안 됨"
        case .running(true): state = "봇톡스 서버 가동 중 · 휴대폰 연결됨"
        case .running(false): state = "봇톡스 서버 가동 중 · 최근 휴대폰 접속 없음"
        }
        button.toolTip = "봇톡스 열기 · \(state)"
        button.setAccessibilityLabel("봇톡스 열기 · \(state)")
    }

    private func refreshConnection() {
        guard !checking,
              let port = Bundle.main.object(forInfoDictionaryKey: "BotTalksPort") as? Int,
              let url = URL(string: "http://127.0.0.1:\(port)/api/mobile-presence") else { return }
        checking = true
        let request = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 3)
        URLSession.shared.dataTask(with: request) { [weak self] data, response, _ in
            let presence = (response as? HTTPURLResponse)?.statusCode == 200
                ? data.flatMap { try? JSONDecoder().decode(MobilePresence.self, from: $0) }
                : nil
            let status = presence.map { ServerStatus.running(phoneConnected: $0.connected) } ?? .unavailable
            DispatchQueue.main.async {
                self?.checking = false
                self?.showStatus(status)
            }
        }.resume()
    }

    @objc private func openChat() {
        guard opener?.isRunning != true else { return }
        let process = Process()
        let port = (Bundle.main.object(forInfoDictionaryKey: "BotTalksPort") as? Int)
            .flatMap { (1...65535).contains($0) ? $0 : nil }

        var isDir: ObjCBool = false
        if let rustBin = Bundle.main.object(forInfoDictionaryKey: "BotTalksBin") as? String,
           !rustBin.isEmpty,
           FileManager.default.fileExists(atPath: rustBin, isDirectory: &isDir),
           !isDir.boolValue,
           FileManager.default.isExecutableFile(atPath: rustBin) {
            process.executableURL = URL(fileURLWithPath: rustBin)
            var args = ["open"]
            if let port = port {
                args = ["--port", String(port), "open"]
            }
            process.arguments = args
            process.currentDirectoryURL = URL(fileURLWithPath: rustBin).deletingLastPathComponent()
        } else if let node = Bundle.main.object(forInfoDictionaryKey: "BotTalksNode") as? String,
                  let entry = Bundle.main.object(forInfoDictionaryKey: "BotTalksEntry") as? String,
                  !node.isEmpty, !entry.isEmpty {
            process.executableURL = URL(fileURLWithPath: node)
            process.arguments = [entry, "open"]
            process.currentDirectoryURL = URL(fileURLWithPath: entry).deletingLastPathComponent()
            if let port = port {
                var env = ProcessInfo.processInfo.environment
                env["AGENTTALK_PORT"] = String(port)
                process.environment = env
            }
        } else {
            NSLog("봇톡스 실행 경로를 읽을 수 없습니다.")
            return
        }

        do {
            try process.run()
            opener = process
        } catch {
            NSLog("봇톡스 창 열기에 실패했습니다: %@", error.localizedDescription)
        }
    }
}

let app = NSApplication.shared
let delegate = BotTalksMenuBar()
app.setActivationPolicy(.accessory)
app.delegate = delegate
app.run()
