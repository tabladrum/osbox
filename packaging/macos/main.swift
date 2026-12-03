import AppKit
import Carbon.HIToolbox
import CryptoKit
import EventKit
import Contacts

// MARK: - Engine (the Rust action catalog, over a JSON-lines pipe)

final class Engine {
    private let process = Process()
    private let input = Pipe()
    private let output = Pipe()
    private let queue = DispatchQueue(label: "local.osbox.engine")

    init() throws {
        process.executableURL = Bundle.main.executableURL!.deletingLastPathComponent().appendingPathComponent("osbox")
        process.arguments = ["--stdio"]
        process.standardInput = input
        process.standardOutput = output
        process.standardError = FileHandle.standardError
        try process.run()
    }

    func ask(_ text: String, preview: String, completion: @escaping (Result<[String: Any], Error>) -> Void) {
        queue.async {
            let result: Result<[String: Any], Error> = Result {
                var request = try JSONSerialization.data(withJSONObject: ["text": text, "preview": preview])
                request.append(10)
                try self.input.fileHandleForWriting.write(contentsOf: request)
                var response = Data()
                while !response.contains(10) {
                    let chunk = self.output.fileHandleForReading.availableData
                    guard !chunk.isEmpty, response.count + chunk.count <= 2 * 1024 * 1024 else {
                        throw NSError(domain: "OSBox", code: 1, userInfo: [NSLocalizedDescriptionKey: "The engine stopped responding. Quit and reopen OSBox."])
                    }
                    response.append(chunk)
                }
                guard let value = try JSONSerialization.jsonObject(with: response) as? [String: Any] else {
                    throw NSError(domain: "OSBox", code: 2, userInfo: [NSLocalizedDescriptionKey: "The engine returned an invalid response."])
                }
                return value
            }
            DispatchQueue.main.async { completion(result) }
        }
    }

    func stop() {
        try? input.fileHandleForWriting.close()
        if process.isRunning { process.terminate() }
    }
}

// MARK: - The floating command bar

/// A borderless panel that can still take keyboard input, like Spotlight.
final class BarPanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { true }
}

/// A rounded "chip" button for suggestions.
final class Chip: NSButton {
    var payload = ""
    convenience init(_ title: String, symbol: String? = nil, payload: String, target: AnyObject, action: Selector) {
        self.init(title: title, target: target, action: action)
        self.payload = payload
        bezelStyle = .inline
        controlSize = .regular
        font = .systemFont(ofSize: 12.5, weight: .medium)
        if let symbol, let image = NSImage(systemSymbolName: symbol, accessibilityDescription: nil) {
            self.image = image
            imagePosition = .imageLeading
        }
        setAccessibilityLabel(title)
    }
}

/// One clickable result: a title and a grey detail line, highlighted on hover,
/// with an optional button on the right ("Join", "Show in Finder", "Text").
final class ItemRow: NSView {
    private let open: String
    private let onOpen: (String) -> Void
    private var tracking: NSTrackingArea?

    init(label: String, detail: String, open: String, extra: (String, String)?, onOpen: @escaping (String) -> Void) {
        self.open = open
        self.onOpen = onOpen
        super.init(frame: .zero)
        wantsLayer = true
        layer?.cornerRadius = 8
        let title = NSTextField(labelWithString: label)
        title.font = .systemFont(ofSize: 13.5, weight: .medium)
        title.lineBreakMode = .byTruncatingTail
        let sub = NSTextField(labelWithString: detail)
        sub.font = .systemFont(ofSize: 11.5)
        sub.textColor = .secondaryLabelColor
        sub.lineBreakMode = .byTruncatingTail
        let text = NSStackView(views: [title, sub])
        text.orientation = .vertical
        text.alignment = .leading
        text.spacing = 1
        text.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        title.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        sub.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        // A flexible gap keeps the button on the right edge of every row.
        let gap = NSView()
        gap.setContentHuggingPriority(.init(1), for: .horizontal)
        gap.setContentCompressionResistancePriority(.init(1), for: .horizontal)
        var views: [NSView] = [text, gap]
        if let (extraTitle, extraOpen) = extra {
            let button = NSButton(title: extraTitle, target: nil, action: nil)
            button.bezelStyle = .inline
            button.controlSize = .small
            button.setContentHuggingPriority(.required, for: .horizontal)
            button.setContentCompressionResistancePriority(.required, for: .horizontal)
            button.target = self
            button.action = #selector(extraClicked(_:))
            button.identifier = NSUserInterfaceItemIdentifier(extraOpen)
            views.append(button)
        }
        let row = NSStackView(views: views)
        row.spacing = 10
        row.edgeInsets = NSEdgeInsets(top: 5, left: 10, bottom: 5, right: 10)
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: leadingAnchor), row.trailingAnchor.constraint(equalTo: trailingAnchor),
            row.topAnchor.constraint(equalTo: topAnchor), row.bottomAnchor.constraint(equalTo: bottomAnchor),
        ])
        setAccessibilityRole(.button)
        setAccessibilityLabel("\(label), \(detail)")
        toolTip = detail
    }

    required init?(coder: NSCoder) { nil }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let tracking { removeTrackingArea(tracking) }
        let area = NSTrackingArea(rect: bounds, options: [.mouseEnteredAndExited, .activeAlways], owner: self)
        addTrackingArea(area)
        tracking = area
    }

    override func mouseEntered(with event: NSEvent) { layer?.backgroundColor = NSColor.selectedContentBackgroundColor.withAlphaComponent(0.25).cgColor; NSCursor.pointingHand.set() }
    override func mouseExited(with event: NSEvent) { layer?.backgroundColor = nil; NSCursor.arrow.set() }
    override func mouseDown(with event: NSEvent) { onOpen(open) }
    override func accessibilityPerformPress() -> Bool { onOpen(open); return true }
    @objc private func extraClicked(_ sender: NSButton) { onOpen(sender.identifier?.rawValue ?? "") }
}

/// Everyday requests offered while typing, so people discover what OSBox can do.
let suggestions = [
    "turn on dark mode", "turn off dark mode", "why is my Mac slow", "what's taking up my storage", "empty the trash",
    "find my PDF files", "what did I just download", "show my biggest files", "find duplicate files", "tidy my desktop",
    "sort my downloads", "turn wifi off", "turn wifi on", "my internet isn't working", "what is my ip",
    "what is my wifi password", "turn up the volume", "mute", "make the screen brighter", "turn on low power mode",
    "is my Mac up to date", "is my Mac secure", "when was my last backup", "keep my Mac awake for 2 hours", "lock my screen",
    "take a screenshot", "record my screen", "what's on my clipboard", "make a QR code for a link", "convert HEIC to JPG",
    "make these photos smaller for email", "merge these PDFs", "make this PDF smaller", "zip this folder", "open my latest PDF",
    "git status", "save my work", "undo my last commit", "push my work", "install node", "do I have python",
    "what's using port 3000", "set up github access", "what did you change", "undo", "help",
    "set a timer for 10 minutes", "remind me to call mom at 5pm", "what's on my calendar today", "quit all apps", "open activity monitor",
    "show my latest email", "reply to the last email", "search my email for invoice", "what's my next meeting", "join my meeting",
    "when am I free tomorrow", "what's on my calendar this week", "schedule a meeting with Sam tomorrow at 3pm", "call Mom", "facetime Mom",
    "text Sam I'm running late", "mark buy milk as done", "directions to the airport", "what's the weather",
    "catch me up on email", "reply yes to the last email", "remind me about this email tomorrow", "start my workday", "share my screen",
]

/// Clipboard text worth offering to explain: an error message or a command.
func clipboardOffer(_ text: String) -> (title: String, symbol: String)? {
    let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !t.isEmpty, t.count < 4000 else { return nil }
    let lower = t.lowercased()
    let errorWords = ["error", "command not found", "permission denied", "fatal:", "traceback", "err!", "failed", "exception", "cannot find", "no such file", "eaddrinuse", "eacces"]
    if errorWords.contains(where: { lower.contains($0) }) {
        return ("Explain the error you copied", "exclamationmark.bubble")
    }
    let commandStarts = ["$ ", "sudo ", "npm ", "npx ", "brew ", "git ", "curl ", "pip ", "pip3 ", "python3 ", "cd ", "rm ", "chmod ", "docker ", "yarn ", "pnpm ", "node "]
    if commandStarts.contains(where: { lower.hasPrefix($0) }) || (t.contains(" | ") && t.count < 400) {
        return ("Check the command you copied", "terminal")
    }
    return nil
}

final class AppDelegate: NSObject, NSApplicationDelegate, NSTextFieldDelegate, NSWindowDelegate, NSDraggingDestination {
    private var panel: BarPanel!
    private var engine: Engine?
    private var statusItem: NSStatusItem?
    private var hotKeyRef: EventHotKeyRef?
    private var hotKeyLabel = "⌥Space"

    // Bar contents
    private let input = NSTextField()
    private let spinner = NSProgressIndicator()
    private let chips = NSStackView()
    private let card = NSStackView()
    private let cardIcon = NSImageView()
    private let cardTitle = NSTextField(wrappingLabelWithString: "")
    private let answer = NSTextView()
    private var answerScroll: NSScrollView!
    private var answerHeight: NSLayoutConstraint!
    private let buttons = NSStackView()
    private let rows = NSStackView()
    private var rowsScroll: NSScrollView!
    private var rowsHeight: NSLayoutConstraint!
    private let clearButton = NSButton()
    private let applyButton = NSButton(title: "Apply", target: nil, action: nil)
    private let cancelButton = NSButton(title: "Cancel", target: nil, action: nil)
    private let undoButton = NSButton(title: "Undo", target: nil, action: nil)
    private let footer = NSTextField(labelWithString: "")
    private let trace = NSTextView()
    private var traceScroll: NSScrollView!
    private var stack: NSStackView!

    // State
    private var preview = ""
    private var busy = false
    private var canUndo = false
    private var shownText = ""
    private var droppedPath: String?
    private var clipboardSeen = NSPasteboard.general.changeCount
    private var autoHide = true
    /// Another app came forward while a request ran (System Settings, Finder,
    /// Preview…): put the bar away once the answer arrives, so it doesn't cover it.
    private var hideWhenDone = false
    /// The last thing the person asked (not Apply/Cancel), rerun after a permission is granted.
    private var lastAsked = ""
    private var retriedAfterPermission = false
    /// macOS's permission prompt is up: keep the bar while it takes focus.
    private var waitingForPermission = false
    private let eventStore = EKEventStore()
    private let smokeTest = CommandLine.arguments.contains("--smoke-test")
    private var smokeStep = 0
    private let placeholder = "Ask your Mac anything, or paste an error or command"

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        buildMenu()
        buildPanel()
        buildStatusItem()
        registerHotKey()
        installKeyMonitor()
        do { engine = try Engine() }
        catch {
            show(title: "OSBox couldn't start", body: error.localizedDescription, symbol: "xmark.octagon.fill", tint: .systemRed)
            if smokeTest { failSmoke("engine: \(error.localizedDescription)") }
        }
        showWelcome()
        showPanel()
        // `--demo "request"`: shows the bar with that request answered (for screenshots).
        if let i = CommandLine.arguments.firstIndex(of: "--demo"), i + 1 < CommandLine.arguments.count {
            autoHide = false
            input.stringValue = CommandLine.arguments[i + 1]
            if !input.stringValue.isEmpty { runRequest() }
        }
        if smokeTest {
            autoHide = false
            traceScroll.isHidden = false
            guard input.placeholderString == placeholder else { failSmoke("Input placeholder") }
            input.stringValue = "printf 'native-shell-ok\\n'"
            runRequest()
        }
    }

    // MARK: Building the interface

    private func buildMenu() {
        let menu = NSMenu()
        let appItem = NSMenuItem()
        let appMenu = NSMenu()
        appMenu.addItem(withTitle: "Show OSBox", action: #selector(showPanelAction), keyEquivalent: "")
        appMenu.addItem(withTitle: "Quit OSBox", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        appItem.submenu = appMenu
        menu.addItem(appItem)
        let editItem = NSMenuItem()
        editItem.submenu = NSMenu(title: "Edit")
        for (title, action, key) in [("Cut", "cut:", "x"), ("Copy", "copy:", "c"), ("Paste", "paste:", "v"), ("Select All", "selectAll:", "a")] {
            editItem.submenu!.addItem(withTitle: title, action: Selector(action), keyEquivalent: key)
        }
        menu.addItem(editItem)
        NSApp.mainMenu = menu
    }

    private func buildStatusItem() {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        item.button?.image = NSImage(systemSymbolName: "sparkle.magnifyingglass", accessibilityDescription: "OSBox")
        let menu = NSMenu()
        menu.addItem(withTitle: "Open OSBox", action: #selector(showPanelAction), keyEquivalent: "")
        menu.addItem(withTitle: "What did OSBox change?", action: #selector(showJournal), keyEquivalent: "")
        // The light download has no language model; it can be added here later.
        if !modelInstalled {
            menu.addItem(withTitle: "Add language model…", action: #selector(addModel), keyEquivalent: "")
        }
        menu.addItem(.separator())
        menu.addItem(withTitle: "Quit OSBox", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        item.menu = menu
        statusItem = item
    }

    private func buildPanel() {
        panel = BarPanel(contentRect: NSRect(x: 0, y: 0, width: 720, height: 120),
                         styleMask: [.borderless, .fullSizeContentView], backing: .buffered, defer: false)
        panel.isFloatingPanel = true
        panel.level = .floating
        panel.isMovableByWindowBackground = true
        panel.hasShadow = true
        panel.backgroundColor = .clear
        panel.isOpaque = false
        panel.hidesOnDeactivate = false
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        panel.registerForDraggedTypes([.fileURL])
        // The window forwards file drops to its delegate.
        panel.delegate = self

        let blur = NSVisualEffectView()
        blur.material = .hudWindow
        blur.blendingMode = .behindWindow
        blur.state = .active
        blur.wantsLayer = true
        blur.layer?.cornerRadius = 18
        blur.layer?.masksToBounds = true
        blur.layer?.borderWidth = 0.5
        blur.layer?.borderColor = NSColor.separatorColor.cgColor
        panel.contentView = blur
        // A tinted layer over the blur keeps text readable over busy windows.
        let tint = NSView()
        tint.wantsLayer = true
        tint.layer?.backgroundColor = NSColor.windowBackgroundColor.withAlphaComponent(0.78).cgColor
        tint.translatesAutoresizingMaskIntoConstraints = false
        blur.addSubview(tint)
        NSLayoutConstraint.activate([
            tint.leadingAnchor.constraint(equalTo: blur.leadingAnchor), tint.trailingAnchor.constraint(equalTo: blur.trailingAnchor),
            tint.topAnchor.constraint(equalTo: blur.topAnchor), tint.bottomAnchor.constraint(equalTo: blur.bottomAnchor),
        ])

        // Search row: icon, big field, spinner.
        let icon = NSImageView(image: NSImage(systemSymbolName: "sparkle.magnifyingglass", accessibilityDescription: nil)!)
        icon.symbolConfiguration = .init(pointSize: 22, weight: .medium)
        icon.contentTintColor = .controlAccentColor
        input.font = .systemFont(ofSize: 24, weight: .regular)
        input.isBordered = false
        input.drawsBackground = false
        input.focusRingType = .none
        input.placeholderString = placeholder
        input.delegate = self
        input.target = self
        input.action = #selector(runRequest)
        input.setAccessibilityLabel("Request")
        input.cell?.usesSingleLineMode = true
        input.cell?.isScrollable = true
        spinner.style = .spinning
        spinner.controlSize = .small
        spinner.isDisplayedWhenStopped = false
        clearButton.image = NSImage(systemSymbolName: "xmark.circle.fill", accessibilityDescription: "Clear")
        clearButton.isBordered = false
        clearButton.contentTintColor = .tertiaryLabelColor
        clearButton.target = self
        clearButton.action = #selector(clearAll)
        clearButton.toolTip = "Clear (⌘K)"
        clearButton.setAccessibilityLabel("Clear")
        clearButton.isHidden = true
        let searchRow = NSStackView(views: [icon, input, spinner, clearButton])
        searchRow.spacing = 12
        input.setContentHuggingPriority(.defaultLow, for: .horizontal)

        // Suggestion chips.
        chips.orientation = .horizontal
        chips.spacing = 8
        chips.alignment = .centerY

        // Result card.
        cardIcon.symbolConfiguration = .init(pointSize: 18, weight: .semibold)
        cardTitle.font = .systemFont(ofSize: 15, weight: .semibold)
        cardTitle.maximumNumberOfLines = 3
        cardTitle.isSelectable = true
        let titleRow = NSStackView(views: [cardIcon, cardTitle])
        titleRow.alignment = .top
        titleRow.spacing = 10
        answerScroll = scrollingText(answer, label: "Result")
        answer.font = .systemFont(ofSize: 13.5)
        answer.textContainerInset = NSSize(width: 0, height: 2)
        answerScroll.drawsBackground = false
        answer.drawsBackground = false
        answerHeight = answerScroll.heightAnchor.constraint(equalToConstant: 0)
        answerHeight.isActive = true

        applyButton.bezelStyle = .rounded
        applyButton.keyEquivalent = "\r"
        applyButton.target = self
        applyButton.action = #selector(applyClicked)
        applyButton.setAccessibilityLabel("Apply")
        cancelButton.bezelStyle = .rounded
        cancelButton.target = self
        cancelButton.action = #selector(cancelClicked)
        cancelButton.setAccessibilityLabel("Cancel")
        undoButton.bezelStyle = .rounded
        undoButton.image = NSImage(systemSymbolName: "arrow.uturn.backward", accessibilityDescription: nil)
        undoButton.imagePosition = .imageLeading
        undoButton.target = self
        undoButton.action = #selector(undoClicked)
        undoButton.setAccessibilityLabel("Undo")
        let spacer = NSView()
        spacer.setContentHuggingPriority(.defaultLow, for: .horizontal)
        buttons.setViews([spacer, undoButton, cancelButton, applyButton], in: .leading)
        buttons.spacing = 10

        card.orientation = .vertical
        card.alignment = .leading
        card.spacing = 10
        rows.orientation = .vertical
        rows.alignment = .leading
        rows.spacing = 2
        let flipped = FlippedView()
        flipped.translatesAutoresizingMaskIntoConstraints = false
        rows.translatesAutoresizingMaskIntoConstraints = false
        flipped.addSubview(rows)
        rowsScroll = NSScrollView()
        rowsScroll.hasVerticalScroller = true
        rowsScroll.autohidesScrollers = true
        rowsScroll.drawsBackground = false
        rowsScroll.documentView = flipped
        NSLayoutConstraint.activate([
            rows.leadingAnchor.constraint(equalTo: flipped.leadingAnchor), rows.trailingAnchor.constraint(equalTo: flipped.trailingAnchor),
            rows.topAnchor.constraint(equalTo: flipped.topAnchor), rows.bottomAnchor.constraint(equalTo: flipped.bottomAnchor),
            flipped.widthAnchor.constraint(equalTo: rowsScroll.contentView.widthAnchor),
        ])
        rowsHeight = rowsScroll.heightAnchor.constraint(equalToConstant: 0)
        rowsHeight.isActive = true
        rowsScroll.isHidden = true
        card.setViews([titleRow, rowsScroll, answerScroll, buttons], in: .top)
        card.isHidden = true

        footer.font = .systemFont(ofSize: 11)
        footer.textColor = .tertiaryLabelColor
        footer.stringValue = "↵ ask   ·   ⌘K clear   ·   esc close   ·   drop a file here"

        traceScroll = scrollingText(trace, label: "Debug details")
        trace.font = .monospacedSystemFont(ofSize: 11, weight: .regular)
        traceScroll.isHidden = true
        traceScroll.heightAnchor.constraint(equalToConstant: 90).isActive = true

        let divider = NSBox()
        divider.boxType = .separator
        stack = NSStackView(views: [searchRow, divider, chips, card, traceScroll, footer])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 12
        stack.edgeInsets = NSEdgeInsets(top: 18, left: 20, bottom: 12, right: 20)
        stack.translatesAutoresizingMaskIntoConstraints = false
        blur.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: blur.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: blur.trailingAnchor),
            stack.topAnchor.constraint(equalTo: blur.topAnchor),
            stack.widthAnchor.constraint(equalToConstant: 720),
            searchRow.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -40),
            divider.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -40),
            card.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -40),
            answerScroll.widthAnchor.constraint(equalTo: card.widthAnchor),
            rowsScroll.widthAnchor.constraint(equalTo: card.widthAnchor),
            buttons.widthAnchor.constraint(equalTo: card.widthAnchor),
            traceScroll.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -40),
        ])
    }

    private func scrollingText(_ view: NSTextView, label: String) -> NSScrollView {
        let scroll = NSScrollView()
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.borderType = .noBorder
        view.isEditable = false
        view.isSelectable = true
        view.isVerticallyResizable = true
        view.isHorizontallyResizable = false
        view.autoresizingMask = [.width]
        view.textContainer?.widthTracksTextView = true
        view.setAccessibilityLabel(label)
        scroll.documentView = view
        return scroll
    }

    // MARK: The optional language model

    private var bundledModel: URL { Bundle.main.resourceURL!.appendingPathComponent("router.gguf") }
    private var addedModel: URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("osbox/router.gguf")
    }
    private var modelInstalled: Bool {
        FileManager.default.fileExists(atPath: bundledModel.path) || FileManager.default.fileExists(atPath: addedModel.path)
    }

    /// The model's expected SHA-256, recorded when it was trained (shipped in every build).
    private var expectedModelHash: String? {
        guard let data = try? Data(contentsOf: Bundle.main.resourceURL!.appendingPathComponent("router-provenance.json")),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return nil }
        return json["model_sha256"] as? String
    }

    private func sha256(of url: URL) -> String? {
        guard let handle = try? FileHandle(forReadingFrom: url) else { return nil }
        defer { try? handle.close() }
        var hasher = SHA256()
        while let chunk = try? handle.read(upToCount: 8 << 20), !chunk.isEmpty { hasher.update(data: chunk) }
        return hasher.finalize().map { String(format: "%02x", $0) }.joined()
    }

    /// Adds the separately downloaded model (OSBox-model.zip or router.gguf) after
    /// checking it is exactly the published one.
    @objc private func addModel() {
        let open = NSOpenPanel()
        open.title = "Choose OSBox-model.zip (or router.gguf)"
        open.allowedContentTypes = [.zip, .data]
        open.allowsMultipleSelection = false
        NSApp.activate(ignoringOtherApps: true)
        guard open.runModal() == .OK, let picked = open.url else { return }
        showPanel()
        show(title: "Checking the language model…", body: "", symbol: "hourglass", tint: .secondaryLabelColor)
        DispatchQueue.global(qos: .userInitiated).async {
            var source = picked
            var scratch: URL?
            if picked.pathExtension.lowercased() == "zip" {
                let dir = FileManager.default.temporaryDirectory.appendingPathComponent("osbox-model-\(UUID().uuidString)")
                scratch = dir
                let unzip = Process()
                unzip.executableURL = URL(fileURLWithPath: "/usr/bin/ditto")
                unzip.arguments = ["-x", "-k", picked.path, dir.path]
                try? unzip.run()
                unzip.waitUntilExit()
                let found = FileManager.default.enumerator(at: dir, includingPropertiesForKeys: nil)?.compactMap { $0 as? URL }.first { $0.lastPathComponent == "router.gguf" }
                source = found ?? dir.appendingPathComponent("router.gguf")
            }
            let actual = self.sha256(of: source)
            var result: (String, String, String, NSColor)
            if let actual, let expected = self.expectedModelHash, actual == expected {
                do {
                    try FileManager.default.createDirectory(at: self.addedModel.deletingLastPathComponent(), withIntermediateDirectories: true)
                    let temp = self.addedModel.appendingPathExtension("part")
                    try? FileManager.default.removeItem(at: temp)
                    try FileManager.default.copyItem(at: source, to: temp)
                    try? FileManager.default.removeItem(at: self.addedModel)
                    try FileManager.default.moveItem(at: temp, to: self.addedModel)
                    result = ("Language model added", "OSBox now understands many more ways of saying things, typos included. It stays on this Mac and works offline.", "checkmark.circle.fill", .systemGreen)
                } catch {
                    result = ("Couldn't add the model", error.localizedDescription, "xmark.octagon.fill", .systemRed)
                }
            } else {
                result = ("That isn't OSBox's language model", "Its fingerprint doesn't match the published model, so OSBox didn't use it. Download OSBox-model.zip again from the same page as OSBox.", "xmark.octagon.fill", .systemRed)
            }
            if let scratch { try? FileManager.default.removeItem(at: scratch) }
            DispatchQueue.main.async {
                self.show(title: result.0, body: result.1, symbol: result.2, tint: result.3)
                self.statusItem.map { NSStatusBar.system.removeStatusItem($0) }
                self.buildStatusItem()
            }
        }
    }

    // MARK: Showing and hiding

    @objc private func showPanelAction() { showPanel() }

    private func showPanel() {
        offerClipboard()
        fitPanel(recentre: !panel.isVisible)
        NSApp.activate(ignoringOtherApps: true)
        panel.makeKeyAndOrderFront(nil)
        panel.makeFirstResponder(input)
    }

    private func hidePanel() {
        panel.orderOut(nil)
    }

    func togglePanel() {
        if panel.isVisible && panel.isKeyWindow { hidePanel() } else { showPanel() }
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        showPanel()
        return false
    }

    func applicationDidResignActive(_ notification: Notification) {
        // Like Spotlight: clicking elsewhere puts the bar away (a preview stays pending).
        guard !waitingForPermission else { return }
        if autoHide && !busy { hidePanel() }
        if autoHide && busy { hideWhenDone = true }
    }

    /// Resizes the panel to its content, keeping the top edge in place.
    private func fitPanel(recentre: Bool = false) {
        stack.layoutSubtreeIfNeeded()
        let size = NSSize(width: 720, height: stack.fittingSize.height)
        var frame = panel.frame
        if recentre, let screen = NSScreen.main {
            let top = screen.visibleFrame.maxY - screen.visibleFrame.height * 0.18
            frame.origin.x = screen.visibleFrame.midX - size.width / 2
            frame.origin.y = top - size.height
        } else {
            frame.origin.y += frame.height - size.height
        }
        frame.size = size
        panel.setFrame(frame, display: true, animate: panel.isVisible && !recentre)
    }

    // MARK: Chips

    private func setChips(_ items: [(String, String?, String)]) {
        chips.setViews(items.prefix(5).map { Chip($0.0, symbol: $0.1, payload: $0.2, target: self, action: #selector(chipClicked(_:))) }, in: .leading)
        chips.isHidden = items.isEmpty
    }

    @objc private func chipClicked(_ sender: Chip) {
        input.stringValue = sender.payload
        runRequest()
    }

    private func showWelcome() {
        setChips([
            ("Start my day", "sun.max", "start my workday"),
            ("Why is my Mac slow?", "gauge.with.dots.needle.33percent", "why is my Mac slow"),
            ("Latest email", "envelope", "show my latest email"),
            ("Next meeting", "calendar", "what's my next meeting"),
            ("Help", "questionmark.circle", "help"),
        ])
    }

    private func offerClipboard() {
        let board = NSPasteboard.general
        guard board.changeCount != clipboardSeen, !smokeTest else { return }
        clipboardSeen = board.changeCount
        guard input.stringValue.isEmpty, preview.isEmpty, let text = board.string(forType: .string), let offer = clipboardOffer(text) else { return }
        let body = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let request = offer.symbol == "terminal" ? "is it safe: \(body)" : body
        setChips([(offer.title, offer.symbol, request)] + [("Something else", "sparkle", "help")])
    }

    func controlTextDidChange(_ obj: Notification) {
        updateClearButton()
        let typed = input.stringValue.trimmingCharacters(in: .whitespaces).lowercased()
        guard typed.count >= 2, droppedPath == nil else {
            if typed.isEmpty && preview.isEmpty && card.isHidden { showWelcome() }
            fitPanel()
            return
        }
        let words = typed.split(separator: " ")
        let matches = suggestions.filter { s in
            let l = s.lowercased()
            return l != typed && words.allSatisfy { l.contains($0) }
        }
        setChips(matches.prefix(4).map { ($0, nil, $0) })
        fitPanel()
    }

    // MARK: Keys

    func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
        switch selector {
        case #selector(NSResponder.insertNewline(_:)):
            // Return with an empty box confirms a waiting preview.
            if input.stringValue.trimmingCharacters(in: .whitespaces).isEmpty && !preview.isEmpty {
                applyClicked()
            } else {
                runRequest()
            }
            return true
        case #selector(NSResponder.cancelOperation(_:)):
            escape()
            return true
        case #selector(NSResponder.insertTab(_:)):
            // Tab takes the first suggestion.
            if let first = chips.views.first as? Chip, !chips.isHidden {
                input.stringValue = first.payload
                input.currentEditor()?.moveToEndOfLine(nil)
            }
            return true
        default:
            return false
        }
    }

    private func escape() {
        if !preview.isEmpty {
            cancelClicked()
        } else if !input.stringValue.isEmpty {
            input.stringValue = ""
            droppedPath = nil
            showWelcome()
            fitPanel()
        } else {
            hidePanel()
        }
    }

    private func installKeyMonitor() {
        NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            guard let self, event.window === self.panel else { return event }
            let cmd = event.modifierFlags.contains(.command)
            if cmd && event.charactersIgnoringModifiers == "k" {
                self.clearAll()
                return nil
            }
            if cmd && event.charactersIgnoringModifiers == "d" {
                self.traceScroll.isHidden.toggle()
                self.fitPanel()
                return nil
            }
            if cmd && event.charactersIgnoringModifiers == "z" && self.canUndo && self.input.stringValue.isEmpty {
                self.undoClicked()
                return nil
            }
            if cmd && event.keyCode == UInt16(kVK_Return) && !self.preview.isEmpty {
                self.applyClicked()
                return nil
            }
            if event.keyCode == UInt16(kVK_Escape) && self.panel.firstResponder !== self.input.currentEditor() {
                self.escape()
                return nil
            }
            return event
        }
    }

    private func registerHotKey() {
        var spec = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        InstallEventHandler(GetApplicationEventTarget(), { _, _, data in
            guard let data else { return noErr }
            let me = Unmanaged<AppDelegate>.fromOpaque(data).takeUnretainedValue()
            DispatchQueue.main.async { me.togglePanel() }
            return noErr
        }, 1, &spec, Unmanaged.passUnretained(self).toOpaque(), nil)
        let id = EventHotKeyID(signature: OSType(0x4F53_4258), id: 1)
        // ⌥Space; if another app already has it, ⌃⌥Space.
        for (mods, label) in [(UInt32(optionKey), "⌥Space"), (UInt32(optionKey | controlKey), "⌃⌥Space")] {
            if RegisterEventHotKey(UInt32(kVK_Space), mods, id, GetApplicationEventTarget(), 0, &hotKeyRef) == noErr {
                hotKeyLabel = label
                break
            }
        }
        footer.stringValue = "↵ ask   ·   ⌘K clear   ·   esc close   ·   \(hotKeyLabel) opens OSBox from anywhere   ·   drop a file here"
    }

    // MARK: Dropping a file

    func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation { .copy }

    func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        guard let url = (sender.draggingPasteboard.readObjects(forClasses: [NSURL.self]) as? [URL])?.first else { return false }
        droppedPath = url.path
        let quoted = "\"\(url.path)\""
        input.stringValue = url.lastPathComponent
        let ext = url.pathExtension.lowercased()
        var offers: [(String, String?, String)] = [("Open", "arrow.up.forward.app", "open \(quoted)"), ("Show in Finder", "folder", "reveal \(quoted)")]
        if ["jpg", "jpeg", "png", "heic", "tiff"].contains(ext) {
            offers.append(("Make smaller", "arrow.down.right.and.arrow.up.left", "make \(quoted) smaller"))
            if ext == "heic" { offers.append(("Convert to JPG", "photo", "convert \(quoted) to jpg")) }
        } else if ext == "pdf" {
            offers.append(("Make smaller", "arrow.down.right.and.arrow.up.left", "compress \(quoted)"))
            offers.append(("How many pages?", "doc.text", "how many pages in \(quoted)"))
        } else if ["doc", "docx", "rtf", "pages", "txt"].contains(ext) {
            offers.append(("Make a PDF", "doc.richtext", "convert \(quoted) to pdf"))
        } else if ["mov", "mp4", "m4v"].contains(ext) {
            offers.append(("Make smaller", "arrow.down.right.and.arrow.up.left", "compress \(quoted)"))
        }
        offers.append(("Zip it", "doc.zipper", "zip \(quoted)"))
        setChips(offers)
        card.isHidden = true
        fitPanel()
        return true
    }

    // MARK: Clearing and clickable rows

    /// Back to an empty bar (a waiting preview is cancelled first).
    @objc func clearAll() {
        if !preview.isEmpty && !busy {
            cancelClicked()
            return
        }
        input.stringValue = ""
        droppedPath = nil
        canUndo = false
        card.isHidden = true
        setRows([])
        showWelcome()
        updateClearButton()
        fitPanel()
        panel.makeFirstResponder(input)
    }

    private func updateClearButton() {
        clearButton.isHidden = input.stringValue.isEmpty && card.isHidden
    }

    private func setRows(_ items: [[String: Any]]) {
        rows.arrangedSubviews.forEach { $0.removeFromSuperview() }
        for item in items.prefix(60) {
            let extra = (item["extra"] as? [String: Any]).flatMap { e -> (String, String)? in
                guard let t = e["title"] as? String, let o = e["open"] as? String else { return nil }
                return (t, o)
            }
            let row = ItemRow(label: item["label"] as? String ?? "", detail: item["detail"] as? String ?? "", open: item["open"] as? String ?? "", extra: extra) { [weak self] what in self?.openItem(what) }
            rows.addArrangedSubview(row)
            row.widthAnchor.constraint(equalTo: rows.widthAnchor).isActive = true
        }
        rowsScroll.isHidden = items.isEmpty
        rows.layoutSubtreeIfNeeded()
        rowsHeight.constant = min(rows.fittingSize.height, 330)
    }

    /// What a click on a row (or its button) does.
    func openItem(_ what: String) {
        let (kind, value) = what.firstIndex(of: ":").map { (String(what[..<$0]), String(what[what.index(after: $0)...])) } ?? ("", what)
        switch kind {
        case "ask":
            input.stringValue = value
            runRequest()
            return
        case "url":
            if let url = URL(string: value) { NSWorkspace.shared.open(url) }
        case "path":
            NSWorkspace.shared.open(URL(fileURLWithPath: value))
        case "reveal":
            NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: value)])
        case "mail":
            guard Int(value) != nil else { return }
            var error: NSDictionary?
            NSAppleScript(source: "tell application \"Mail\"\nopen (first message of inbox whose id is \(value))\nactivate\nend tell")?.executeAndReturnError(&error)
        default:
            return
        }
        // Like Spotlight: the bar steps aside for what you opened (⌥Space brings it back).
        if autoHide { hidePanel() }
    }

    // MARK: Requests

    @objc func runRequest() {
        var text = input.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        if let path = droppedPath, text == (path as NSString).lastPathComponent { text = "open \"\(path)\"" }
        guard !busy, !text.isEmpty, let engine else { return }
        guard text.utf8.count <= 4096 else {
            show(title: "That's too long", body: "Please shorten your request to 4096 bytes or fewer.", symbol: "exclamationmark.triangle.fill", tint: .systemOrange)
            return
        }
        let controls = ["apply", "cancel", "quit", "help", "show native capabilities", "show training files", "train my model", "show my commands"]
        if !controls.contains(text.lowercased()) && !["shell:", "terminal:", "plan:", "working folder:", "manual:", "app dictionary:"].contains(where: { text.lowercased().hasPrefix($0) }) {
            text = "Plan: " + text
        }
        if !["apply", "cancel", "undo"].contains(input.stringValue.lowercased()) { lastAsked = text }
        busy = true
        hideWhenDone = false
        spinner.startAnimation(nil)
        [applyButton, cancelButton, undoButton].forEach { $0.isEnabled = false }
        engine.ask(text, preview: preview) { [weak self] result in
            guard let self else { return }
            self.busy = false
            self.spinner.stopAnimation(nil)
            [self.applyButton, self.cancelButton, self.undoButton].forEach { $0.isEnabled = true }
            switch result {
            case .success(let value):
                self.preview = value["pending"] as? String ?? ""
                self.canUndo = value["undo"] as? Bool ?? false
                self.trace.string = "\(value["debug"] as? String ?? "")\nElapsed: \(value["elapsed_ms"] ?? 0) ms"
                self.present(value)
                self.input.stringValue = ""
                self.droppedPath = nil
                if self.smokeTest { self.checkSmoke(value); return }
                if value["quit"] as? Bool == true { NSApp.terminate(nil); return }
                // The answer opened another window: step aside (⌥Space brings this card back).
                if self.hideWhenDone || (!NSApp.isActive && self.autoHide) {
                    self.hideWhenDone = false
                    if self.preview.isEmpty { self.hidePanel(); return }
                }
            case .failure(let error):
                self.preview = ""
                self.canUndo = false
                self.show(title: "Something went wrong", body: error.localizedDescription, symbol: "xmark.octagon.fill", tint: .systemRed)
                if self.smokeTest { self.failSmoke(error.localizedDescription) }
            }
            self.panel.makeFirstResponder(self.input)
        }
    }

    @objc private func applyClicked() {
        guard !busy, !preview.isEmpty else { return }
        input.stringValue = "Apply"
        runRequest()
    }

    @objc private func cancelClicked() {
        guard !busy, !preview.isEmpty else { return }
        input.stringValue = "Cancel"
        runRequest()
    }

    @objc private func undoClicked() {
        guard !busy, canUndo else { return }
        input.stringValue = "undo"
        runRequest()
    }

    @objc private func showJournal() {
        showPanel()
        input.stringValue = "what did you change"
        runRequest()
    }

    // MARK: The result card

    /// Turns an engine reply into a card: an icon and a headline, details, and
    /// buttons named after what they do.
    private func present(_ value: [String: Any]) {
        var text = value["text"] as? String ?? "No result"
        let pending = !preview.isEmpty
        for typed in ["Type Apply or Cancel.", "Type Apply to do it, or Cancel and say it another way.", "Type Apply only if this is the right drive."] {
            text = text.replacingOccurrences(of: typed, with: "")
        }
        text = text.trimmingCharacters(in: .newlines)
        shownText = text
        let lower = text.lowercased()
        let (symbol, tint): (String, NSColor) = {
            if lower.contains("🛑") || lower.hasPrefix("osbox can't help") { return ("xmark.octagon.fill", .systemRed) }
            if pending { return (value["danger"] as? Bool == true ? "exclamationmark.triangle.fill" : "hand.raised.fill", value["danger"] as? Bool == true ? .systemOrange : .controlAccentColor) }
            if lower.hasPrefix("i can't do that yet") || lower.hasPrefix("i couldn't") || lower.contains("didn't work") || lower.hasPrefix("nothing") { return ("questionmark.circle.fill", .secondaryLabelColor) }
            if value["read_only"] as? Bool == true || value["undo"] == nil { return ("info.circle.fill", .controlAccentColor) }
            return ("checkmark.circle.fill", .systemGreen)
        }()
        // The first line is the headline when it's short; the rest are details.
        var title = text
        var body = ""
        if let cut = text.range(of: "\n") {
            let first = String(text[..<cut.lowerBound])
            if first.count <= 120 {
                title = first
                body = String(text[cut.upperBound...]).trimmingCharacters(in: .newlines)
            }
        }
        // A long first line: its first sentence is the headline.
        if title.count > 120 {
            let firstLine = title
            if let end = firstLine.range(of: #"[.?!:](\s|$)"#, options: .regularExpression), firstLine.distance(from: firstLine.startIndex, to: end.lowerBound) <= 110 {
                title = String(firstLine[..<end.upperBound]).trimmingCharacters(in: .whitespaces)
                let rest = String(firstLine[end.upperBound...]).trimmingCharacters(in: .whitespaces)
                body = [rest, body].filter { !$0.isEmpty }.joined(separator: "\n")
            } else {
                body = [firstLine, body].filter { !$0.isEmpty }.joined(separator: "\n")
                title = pending ? "\(value["verb"] as? String ?? "Apply")?" : "Here's what I found"
            }
        }
        // With clickable rows, the list lines in the text are shown as rows instead.
        let items = value["items"] as? [[String: Any]] ?? []
        if !items.isEmpty {
            body = body.split(separator: "\n", omittingEmptySubsequences: false)
                .filter { line in
                    let t = line.trimmingCharacters(in: .whitespaces)
                    return !(line.hasPrefix(" ") || line.hasPrefix("\t") || t.hasPrefix("•") || t.hasPrefix("●") || t.hasPrefix("📁") || t.hasPrefix("📄"))
                }
                .joined(separator: "\n")
                .replacingOccurrences(of: #"\s*Showing \d+ here \([^)]*\):"#, with: "", options: .regularExpression)
                .trimmingCharacters(in: .whitespacesAndNewlines)
        }
        show(title: title, body: body, symbol: symbol, tint: tint)
        setRows(items)
        applyButton.title = (value["verb"] as? String) ?? "Apply"
        applyButton.hasDestructiveAction = value["danger"] as? Bool == true
        applyButton.bezelColor = applyButton.hasDestructiveAction ? .systemRed : nil
        applyButton.isHidden = !pending
        cancelButton.isHidden = !pending
        undoButton.isHidden = pending || !canUndo
        undoButton.title = "Undo  ⌘Z"
        buttons.isHidden = applyButton.isHidden && undoButton.isHidden
        setChips([])
        if pending { panel.makeFirstResponder(input) }
        fitPanel()
        askPermissionIfNeeded(text)
    }

    // MARK: Permissions macOS only grants to the app itself

    private enum Permission { case calendar, reminders, contacts }

    /// "OSBox needs your permission to use …": ask macOS from the app (its Allow
    /// prompt appears and OSBox is listed in Privacy & Security), then run the
    /// request again. If it was turned off before, open the right Settings page.
    private func askPermissionIfNeeded(_ text: String) {
        let need: Permission? = text.contains("permission to use your calendar") ? .calendar
            : text.contains("permission to use Reminders") ? .reminders
            : text.contains("permission to use your contacts") ? .contacts : nil
        guard let need, !smokeTest else { return }
        let (name, anchor): (String, String) = {
            switch need {
            case .calendar: return ("your calendar", "Privacy_Calendars")
            case .reminders: return ("Reminders", "Privacy_Reminders")
            case .contacts: return ("your contacts", "Privacy_Contacts")
            }
        }()
        let undecided: Bool = {
            switch need {
            case .calendar: return EKEventStore.authorizationStatus(for: .event) == .notDetermined
            case .reminders: return EKEventStore.authorizationStatus(for: .reminder) == .notDetermined
            case .contacts: return CNContactStore.authorizationStatus(for: .contacts) == .notDetermined
            }
        }()
        let finished: (Bool) -> Void = { [weak self] granted in
            DispatchQueue.main.async {
                guard let self else { return }
                self.waitingForPermission = false
                self.showPanel()
                if granted {
                    self.show(title: "OSBox can use \(name) now", body: "", symbol: "checkmark.circle.fill", tint: .systemGreen)
                    // Run what the person asked for, once.
                    if !self.retriedAfterPermission, !self.lastAsked.isEmpty {
                        self.retriedAfterPermission = true
                        self.input.stringValue = self.lastAsked.hasPrefix("Plan: ") ? String(self.lastAsked.dropFirst(6)) : self.lastAsked
                        self.runRequest()
                    }
                } else {
                    self.openPrivacyPage(anchor, name: name)
                }
            }
        }
        if undecided {
            retriedAfterPermission = false
            waitingForPermission = true
            show(title: "macOS will ask whether OSBox may use \(name)", body: "Click Allow in the box that appears. OSBox only reads or adds what you ask for, and nothing leaves your Mac.", symbol: "hand.raised.fill", tint: .controlAccentColor)
            NSApp.activate(ignoringOtherApps: true)
            switch need {
            case .calendar: eventStore.requestFullAccessToEvents { granted, _ in finished(granted) }
            case .reminders: eventStore.requestFullAccessToReminders { granted, _ in finished(granted) }
            case .contacts: CNContactStore().requestAccess(for: .contacts) { granted, _ in finished(granted) }
            }
        } else if !retriedAfterPermission {
            // Turned off earlier: only System Settings can turn it back on.
            openPrivacyPage(anchor, name: name)
        }
    }

    private func openPrivacyPage(_ anchor: String, name: String) {
        if let url = URL(string: "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?\(anchor)") {
            NSWorkspace.shared.open(url)
        }
        show(title: "Turn on OSBox to let it use \(name)", body: "System Settings › Privacy & Security is open: switch on OSBox in the list, then ask again.", symbol: "hand.raised.fill", tint: .systemOrange)
    }

    private func show(title: String, body: String, symbol: String, tint: NSColor) {
        cardIcon.image = NSImage(systemSymbolName: symbol, accessibilityDescription: nil)
        cardIcon.contentTintColor = tint
        cardTitle.stringValue = title
        // Command output, manuals and lists read better in a fixed-width font.
        let monospaced = body.contains("macOS command reference") || body.contains("Exit status") || body.contains("This command:") || body.contains("\n  ") && body.split(separator: "\n").count > 6
        answer.font = monospaced ? .monospacedSystemFont(ofSize: 12.5, weight: .regular) : .systemFont(ofSize: 13.5)
        answer.string = body
        answer.textColor = .labelColor
        answerScroll.isHidden = body.isEmpty
        if !body.isEmpty, let manager = answer.layoutManager, let container = answer.textContainer {
            answer.frame.size.width = 680
            manager.ensureLayout(for: container)
            let height = manager.usedRect(for: container).height + 8
            answerHeight.constant = min(max(height, 20), 340)
        }
        buttons.isHidden = true
        card.isHidden = false
        setRows([])
        updateClearButton()
        fitPanel()
    }

    // MARK: Self-test (run by the package verifier)

    /// The full text of the current answer, as the tests read it.
    private var answerText: String { "\(cardTitle.stringValue)\n\(answer.string)" }

    private func checkSmoke(_ result: [String: Any]) {
        let monospace = answer.font?.fontDescriptor.symbolicTraits.contains(.monoSpace) == true
        if smokeStep == 0 {
            guard panel.isVisible, !traceScroll.isHidden, !preview.isEmpty, statusItem != nil,
                  answerText.contains("Run this in"), answerText.contains("native-shell-ok"),
                  !answerText.contains("Type Apply"), !applyButton.isHidden, !cancelButton.isHidden,
                  applyButton.title == "Run", input.placeholderString == placeholder else {
                failSmoke("Pasted command preview failed: \(result)")
            }
            print("PASS native command bar, menu-bar icon, Debug, pasted command preview with a Run button")
            smokeStep = 3
            applyButton.performClick(nil)
        } else if smokeStep == 3 {
            guard answerText.contains("Finished"), answerText.contains("native-shell-ok"), preview.isEmpty, applyButton.isHidden else {
                failSmoke("Confirmed command execution failed: \(result)")
            }
            print("PASS native Run button runs the command and hides the buttons")
            smokeStep = 4
            input.stringValue = "I want to learn sed command"
            runRequest()
        } else if smokeStep == 4 {
            guard preview.isEmpty, answerText.contains("sed — macOS command reference"),
                  answerText.contains("NAME"), !answerText.contains("\u{8}"),
                  !answerText.contains("NNAAMMEE"), monospace else {
                failSmoke("Native reference rendering failed: \(result)")
            }
            print("PASS native learn-sed reference, clean text and monospaced display")
            smokeStep = 5
            input.stringValue = "Shell: man sed"
            runRequest()
        } else if smokeStep == 5 {
            guard !preview.isEmpty, result["script"] as? String == "man sed", !applyButton.isHidden else {
                failSmoke("Manual shell preview failed: \(result)")
            }
            smokeStep = 6
            applyButton.performClick(nil)
        } else if smokeStep == 6 {
            guard preview.isEmpty, answerText.contains("Exit status: 0"),
                  answerText.contains("NAME"), !answerText.contains("\u{8}"),
                  !answerText.contains("NNAAMMEE") else {
                failSmoke("Applied manual rendering failed: \(result)")
            }
            print("PASS native applied-manual rendering")
            smokeStep = 7
            input.stringValue = "do you know how to turn display brightness down"
            runRequest()
        } else if smokeStep == 7 {
            guard preview.isEmpty, answerText.contains("I can do that for you"),
                  answerText.contains("decrease brightness"), applyButton.isHidden else {
                failSmoke("Native how-to reference failed: \(result)")
            }
            print("PASS native brightness how-to reference without Apply")
            smokeStep = 8
            input.stringValue = "how bright is the screen"
            runRequest()
        } else if smokeStep == 8 {
            guard preview.isEmpty, result["script"] == nil,
                  answerText.contains("brightness is") || answerText.contains("built-in screen"),
                  (result["debug"] as? String ?? "").contains("Action catalog") else {
                failSmoke("Read-only catalog action failed: \(result)")
            }
            print("PASS native catalog action reads brightness without Apply")
            smokeStep = 9
            input.stringValue = "what is shell"
            runRequest()
        } else if smokeStep == 9 {
            guard preview.isEmpty, result["script"] == nil, !answerText.contains("Run this in") else {
                failSmoke("Question offered as a command: \(result)")
            }
            print("PASS native question is not run as a command")
            // Typing filters suggestion chips.
            input.stringValue = "dark"
            controlTextDidChange(Notification(name: NSControl.textDidChangeNotification))
            guard !chips.isHidden, chips.views.contains(where: { ($0 as? Chip)?.payload == "turn on dark mode" }) else {
                failSmoke("Suggestion chips didn't appear while typing")
            }
            print("PASS native suggestion chips while typing")
            guard clipboardOffer("zsh: command not found: claude") != nil, clipboardOffer("npm install") != nil, clipboardOffer("hello") == nil else {
                failSmoke("Clipboard error detection")
            }
            print("PASS native clipboard error and command detection")
            // The fingerprint check that "Add language model…" uses.
            if FileManager.default.fileExists(atPath: bundledModel.path) {
                guard let expected = expectedModelHash, sha256(of: bundledModel) == expected else { failSmoke("Model fingerprint check") }
                print("PASS native language-model fingerprint check")
            } else {
                guard expectedModelHash != nil else { failSmoke("Light build lacks the model fingerprint record") }
                print("PASS native light build: model optional, fingerprint record present")
            }
            smokeStep = 10
            input.stringValue = "empty trash"
            runRequest()
        } else if smokeStep == 10 {
            guard !preview.isEmpty, !applyButton.isHidden, applyButton.hasDestructiveAction, applyButton.title == "Empty Trash" else {
                failSmoke("Empty Trash preview didn't show a red Empty Trash button: \(result) title=\(applyButton.title)")
            }
            smokeStep = 12
            cancelButton.performClick(nil)
        } else if smokeStep == 12 {
            guard preview.isEmpty, applyButton.isHidden, answerText.contains("cleared") else {
                failSmoke("Cancel button failed: \(result)")
            }
            print("PASS native Cancel button clears the preview and hides the buttons")
            smokeStep = 13
            input.stringValue = "list files in /System/Applications"
            runRequest()
        } else if smokeStep == 13 {
            // Lists come back as clickable rows; Clear empties the bar.
            guard !rowsScroll.isHidden, rows.arrangedSubviews.count >= 3, rows.arrangedSubviews.first is ItemRow, !clearButton.isHidden else {
                failSmoke("Folder listing didn't show clickable rows: \(result)")
            }
            print("PASS native clickable result rows (\(rows.arrangedSubviews.count))")
            clearAll()
            guard card.isHidden, rowsScroll.isHidden, clearButton.isHidden, input.stringValue.isEmpty, !chips.isHidden else {
                failSmoke("Clear didn't reset the bar")
            }
            print("PASS native Clear resets the bar")
            smokeStep = 11
            input.stringValue = "Quit"
            runRequest()
        } else {
            guard result["quit"] as? Bool == true else { failSmoke("Quit failed") }
            print("PASS native Quit")
            NSApp.terminate(nil)
        }
    }

    private func failSmoke(_ message: String) -> Never {
        fputs("FAIL \(message)\n", stderr)
        engine?.stop()
        exit(1)
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }
    func applicationWillTerminate(_ notification: Notification) { engine?.stop() }
}

/// A document view that lays out from the top (for scrolling lists of rows).
final class FlippedView: NSView {
    override var isFlipped: Bool { true }
}

let app = NSApplication.shared
let delegate = AppDelegate()
app.delegate = delegate
app.run()
