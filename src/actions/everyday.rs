//! Everyday Mac activities found missing in acceptance testing: Notes, a stopwatch,
//! time arithmetic, Photos, Music playlists, new documents, spelling, desktop
//! icons, Mission Control, clearing Downloads, scheduled shutdown and startup.
//! Where macOS doesn't let another app make a change (Siri, Touch ID, iCloud,
//! notifications…), a guide opens the exact System Settings page or app and says
//! what to click: a handoff to macOS instead of "I can't do that".
use super::router::Req;
use super::{apps, done, mac, Act, Context, Outcome};
use std::path::PathBuf;

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Action {
    /// Opens a settings page or app and shows the steps (GUIDES row).
    Guide(usize),
    NotesList,
    NoteRead(Option<String>),
    NoteAppend { note: String, text: String },
    Stopwatch(Watch),
    TimeFromNow(i64),
    PhotosCount,
    Shuffle,
    LikeSong,
    PlaylistNew(String),
    PlaylistAdd(String),
    NewDocument(Doc),
    Spell(String),
    DesktopIcons(bool),
    AllWindows,
    NewFinderWindow,
    ClearDownloads,
    PowerSchedule { what: Power, hour: u32, minute: u32 },
    ClipboardOneLine,
    CopyDate,
    OpenClipboardLink,
    /// A task from Apple's Mac User Guide, and the next closest ones.
    Apple(usize, Vec<usize>),
    /// Several guide tasks equally likely: ask which one.
    AppleChoices(Vec<usize>),
    /// Finder: ask before emptying the Trash (true) or not.
    TrashWarning(bool),
    /// Finder: remove items from the Trash after 30 days.
    TrashAutoEmpty(bool),
    /// What woke the Mac recently (pmset log).
    WakeReasons,
    /// What is keeping the Mac awake now (pmset assertions).
    SleepBlockers,
    /// What's plugged into the Mac's ports (USB, Thunderbolt).
    Ports,
    /// The front Finder window's view: icon, list, column, gallery.
    FinderView(#[serde(deserialize_with = "crate::actions::typed::static_str")] crate::actions::typed::Fixed),
    /// Finder lists folders before files.
    FoldersFirst(bool),
    /// Leave a file or folder out of Time Machine backups (or put it back).
    BackupExclude { path: Option<String>, exclude: bool },
    /// Copy the selected file to /Users/Shared for everyone on this Mac.
    ShareWithUsers,
    OpenSiri,
    /// The folder requests work in: the terminal's folder for `o`, else Finder's.
    WhereAmI,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum Watch {
    Start,
    Stop,
    Show,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum Doc {
    Text,
    Spreadsheet,
    Presentation,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum Power {
    Shutdown,
    Startup,
}

/// (phrases, what it is, the steps, where to open: a settings page, "app:Name", or "").
pub const GUIDES: &[(&[&str], &str, &str, &str)] = &[
    (&["live captions", "captions on", "turn on captions", "subtitles for everything"], "Live Captions", "Turn on Live Captions: macOS then writes subtitles for any speech your Mac plays (calls, videos), right on the screen, without the internet.", "x-apple.systempreferences:com.apple.Accessibility-Settings.extension?LiveCaptions"),
    (&["reduce motion", "less animation", "stop the animations", "turn off animations"], "Reduce Motion", "Under Display, turn on Reduce Motion: windows and spaces then fade instead of sliding and zooming.", "x-apple.systempreferences:com.apple.Accessibility-Settings.extension?Display"),
    (&["true tone"], "True Tone", "Turn True Tone on or off under the display's settings. True Tone warms the colours to match the room's light; turn it off for accurate colours (photo editing).", "com.apple.Displays-Settings.extension"),
    (&["screen sleep after", "display sleep", "screen turns off too fast", "screen goes black too fast", "screen turns off too quickly", "turn display off after", "screen sleep", "screen off after", "screen stay on longer", "keep the screen on longer", "screen to stay on"], "Screen sleep time", "Set “Turn display off on battery when inactive” and “…on power adapter when inactive” to the time you want. To stop it sleeping just for now, say “keep my Mac awake”.", "com.apple.Lock-Screen-Settings.extension"),
    (&["two monitors", "second monitor", "second screen", "external monitor", "external display", "arrange my displays", "arrange displays", "mirror my display", "mirror displays", "extend my display", "use two screens"], "Displays", "Plug the monitor in (USB-C, HDMI or an adapter). Under Displays, click Arrange… to drag the screens into the order they sit on your desk, or choose “Mirror” to show the same thing on both. Use “Use as” to pick which one is the main screen.", "com.apple.Displays-Settings.extension"),
    (&["minimize all windows", "minimise all windows", "minimize everything", "minimise everything"], "Minimising windows", "Press ⌥⌘M (Option-Command-M) to minimise every window of the app you're in; ⌘M minimises one. To see the desktop instead, say “show my desktop”.", ""),
    (&["windows side by side", "side by side", "split screen", "split the screen", "tile windows", "tile these windows"], "Side-by-side windows", "Hover over the window's green button and choose Left or Right (or Tile › Fill Left Half), then click the other window for the other half. Or drag a window to the left or right edge of the screen until an outline appears.", ""),
    (&["full screen", "fullscreen", "maximize this window", "maximise this window", "make this window bigger"], "Full screen", "Press ⌃⌘F (Control-Command-F), or click the window's green button. Press Esc or ⌃⌘F again to leave. To fill the screen without full-screen mode, double-click the window's title bar.", ""),
    (&["next desktop", "switch desktop", "switch desktops", "other desktop", "add a desktop", "new desktop", "another desktop", "spaces"], "Desktops (Spaces)", "Swipe left or right with three fingers on the trackpad (or press ⌃→ / ⌃←) to move between desktops. To add one, say “show all windows” (Mission Control), then click + at the top right.", ""),
    (&["control center", "control centre"], "Control Center", "Click the two-switches icon at the top right of the screen (next to the clock): Wi-Fi, Bluetooth, sound, brightness, Focus and screen mirroring are all there. On this page you choose which ones also get their own icon in the menu bar.", "com.apple.ControlCenter-Settings.extension"),
    (&["notification center", "notification centre", "clear all notifications", "clear my notifications", "dismiss notifications", "see my notifications", "show my notifications", "old notifications"], "Notification Center", "Click the date and time at the top right of the screen (or swipe left from the right edge of the trackpad with two fingers). Hover over a group and click ✕ › Clear All to dismiss them. To stop an app's notifications, say “turn off notifications for” and its name.", ""),
    (&["hide the menu bar", "hide menu bar", "auto hide the menu bar", "automatically hide the menu bar"], "Hiding the menu bar", "Set “Automatically hide and show the menu bar” to Always. It then slides down when you move the pointer to the top of the screen.", "com.apple.ControlCenter-Settings.extension"),
    (&["date in the menu bar", "show the date", "show seconds", "clock in the menu bar", "analog clock", "show the day of the week"], "The menu bar clock", "Click Clock Options… at the bottom of this page: choose to show the date, the day of the week, seconds, or an analog clock.", "com.apple.ControlCenter-Settings.extension"),
    (&["set the date and time automatically", "date and time automatically", "time is wrong", "clock is wrong", "wrong time", "set the time", "change the date"], "Date & Time", "Turn on “Set time and date automatically”: your Mac then keeps exact time from Apple. Say “change the time zone” if the hour is off by a whole number of hours.", "com.apple.Date-Time-Settings.extension"),
    (&["three finger drag", "3 finger drag", "drag with three fingers"], "Three-finger drag", "Open Pointer Control › Trackpad Options…, turn on “Use trackpad for dragging” and choose “Three Finger Drag”.", "x-apple.systempreferences:com.apple.Accessibility-Settings.extension?PointerControl"),
    (&["siri"], "Siri", "Turn Siri on or off, change its voice, language and the keyboard shortcut that starts it. “Listen for” sets whether “Siri” / “Hey Siri” wakes it.", "com.apple.Siri-Settings.extension"),
    (&["touch id", "fingerprint", "finger print"], "Touch ID", "Click “Add Fingerprint” and rest your finger on the Touch ID key (top right of the keyboard) as asked. Here you also choose what Touch ID unlocks: the Mac, Apple Pay, passwords.", "com.apple.Touch-ID-Settings.extension"),
    (&["profile picture", "user picture", "account picture", "my picture", "login picture"], "Your picture", "Click your picture next to your name and choose an emoji, a photo, or take one with the camera.", "com.apple.Users-Groups-Settings.extension"),
    (&["change my user name", "change my username", "change my account name", "rename my account", "change my name on the mac"], "Your name", "Click ⓘ next to your account to change the name shown on the login screen. (The short account name of your home folder is best left as it is: changing it can break apps.)", "com.apple.Users-Groups-Settings.extension"),
    (&["switch user", "switch users", "fast user switching", "change user"], "Switching user", "Turn on “Fast User Switching” in Control Center's settings (show it in the menu bar); then click the person icon in the menu bar to switch without logging out. Or say “lock my Mac” and pick the other account on the lock screen.", "com.apple.ControlCenter-Settings.extension"),
    (&["find my mac", "find my macbook", "turn on find my"], "Find My Mac", "Click your name at the top, then iCloud › Find My Mac, and turn it on. Then a lost Mac can be located, locked or erased from icloud.com/find or the Find My app on your iPhone.", "com.apple.systempreferences.AppleIDSettings"),
    (&["test my microphone", "test the microphone", "check my microphone", "is my microphone working", "is my mic working", "test my mic", "my mic isn't working", "microphone isn't working", "microphone doesn't work", "mic doesn't work"], "Testing the microphone", "Under Input, pick the microphone and speak: the “Input level” bars should move. If they don't, raise “Input volume”, and check the app has permission in Privacy & Security › Microphone. To hear yourself back, say “record a voice memo”.", "x-apple.systempreferences:com.apple.Sound-Settings.extension?input"),
    (&["is my camera on", "camera light", "green light", "orange dot", "who is using my microphone", "who is using my camera", "is someone watching", "is my mic on", "which app is using"], "Camera and microphone in use", "A green light next to the camera means it's on; an orange dot in the menu bar means the microphone is on. Open Control Center (top right): the app using them is named at the top. The light can't be turned off separately: it's a safety feature. Here you see which apps are allowed to use the camera.", "x-apple.systempreferences:com.apple.preference.security?Privacy_Camera"),
    (&["paste as plain text", "paste without formatting", "paste without the formatting", "paste plain text"], "Paste without formatting", "Press ⌥⇧⌘V (Option-Shift-Command-V) instead of ⌘V: the text takes on the style around it. Or say “make my clipboard plain text” first.", ""),
    (&["airplane mode", "aeroplane mode", "flight mode"], "Airplane mode", "A Mac has no Airplane mode switch. On a plane, turn off Wi-Fi and Bluetooth: say “turn wifi off” and “turn bluetooth off”. Your Mac sends nothing wirelessly with both off.", ""),
    (&["update tonight", "install the update tonight", "install updates overnight", "update later", "automatic updates", "update automatically"], "Updating overnight", "Click Update Now and then choose “Try Tonight” when it offers, or turn on Automatic Updates (ⓘ next to it) so macOS installs them overnight while your Mac is charging.", "com.apple.Software-Update-Settings.extension"),
    (&["change the icon of", "change a folder icon", "change folder icon", "custom icon", "change the folder icon"], "Changing an icon", "Copy a picture (open it in Preview, ⌘A, ⌘C). Then select the folder in Finder, press ⌘I, click the small icon at the top left of the Info window and press ⌘V. To undo, click that icon and press Delete.", ""),
    (&["restore a file from time machine", "restore from time machine", "get a file from time machine", "go back in time machine", "restore from backup", "restore a file from my backup", "enter time machine", "open time machine"], "Restoring from Time Machine", "With the backup drive connected, open the folder the file was in, then open Time Machine: use the arrows or timeline on the right to go back to a day when the file was there, select it and click Restore.", "app:Time Machine"),
    (&["burn a disk", "burn a cd", "burn a dvd", "burn cd", "burn dvd"], "Burning a disc", "Most Macs have no disc drive; you need an external USB one (Apple's SuperDrive works). Then in Finder, select the files, right-click › Burn to Disc…. For music CDs use the Music app: select a playlist › File › Burn Playlist to Disc.", ""),
    (&["icloud drive", "sync my desktop", "desktop and documents to icloud", "desktop and documents in icloud", "sync my documents", "download all icloud files", "download my icloud files", "keep downloaded", "icloud photos", "turn on icloud", "icloud backup", "icloud settings"], "iCloud", "Click your name at the top › iCloud. Turn on iCloud Drive, and under it “Desktop & Documents Folders” to keep them on all your devices. To keep a folder downloaded on this Mac, right-click it in Finder › Keep Downloaded.", "com.apple.systempreferences.AppleIDSettings"),
    (&["share a file with icloud", "icloud link", "share a link to a file", "share a file by link", "collaborate on a file"], "Sharing by link", "Put the file in iCloud Drive, right-click it in Finder › Share › Collaborate or “Copy Link”. Anyone with the link can download it; you can stop sharing the same way.", ""),
    (&["double sided", "double-sided", "both sides", "two sided", "duplex"], "Double-sided printing", "Press ⌘P, open the printer's options (Show Details), and turn on “Two-Sided”. If it's not there, your printer can't print on both sides by itself.", ""),
    (&["reopen my last closed app", "reopen the last app", "reopen last app", "reopen closed tab", "reopen the closed tab", "reopen my last tab", "bring back the tab i closed"], "Reopening what you closed", "In Safari and Chrome, ⇧⌘T reopens the last closed tab. For an app you quit, say “open” and its name; to see what you used recently, open the Apple menu › Recent Items.", ""),
    (&["leaked password", "passwords were leaked", "compromised password", "password security", "passwords leaked", "breached password", "weak passwords"], "Password safety check", "Open the Passwords app and click Security in the sidebar: it lists passwords that were in a data leak, reused, or easy to guess, with a button to change each on its website.", "app:Passwords"),
    (&["dim the keyboard", "keyboard backlight", "keyboard light", "keyboard brightness", "keyboard brighter", "keyboard darker"], "Keyboard light", "Open Control Center (top right) › Keyboard Brightness and drag the slider. Here you can also make it turn off after a while of not typing.", "com.apple.Keyboard-Settings.extension"),
    (&["use stacks", "stacks on desktop", "stack my desktop", "group my desktop files"], "Desktop Stacks", "Click an empty spot on the desktop and choose View › Use Stacks (or right-click the desktop › Use Stacks). Files then group by kind; click a stack to open it. Say “clean up my desktop” to move old files into folders instead.", ""),
    (&["show the sidebar", "finder sidebar", "hide the sidebar", "sidebar is missing"], "Finder sidebar", "In a Finder window press ⌃⌘S (Control-Command-S) to show or hide the sidebar. To choose what it lists, open Finder › Settings › Sidebar.", ""),
    (&["website as an app", "add a website to the dock", "web app", "make an app from a website"], "Websites as apps", "In Safari, open the site, then File › Add to Dock…. It gets its own icon and window, like an app, and you find it in Launchpad.", ""),
    (&["delete old messages", "keep messages for", "messages storage", "clear my messages", "delete my messages"], "Old messages", "In Messages › Settings › General, set “Keep messages” to 30 days or 1 year: older ones are deleted on all your devices. To see how much space they take, say “how much storage do my messages use”.", "app:Messages"),
    (&["read receipts", "read receipt"], "Read receipts", "In Messages › Settings › iMessage, turn “Send read receipts” on or off. You can also change it for one person: open the chat, click their name › Send Read Receipts.", "app:Messages"),
    (&["read my messages", "read my texts", "show my messages", "show my texts", "any new messages", "new texts", "show my imessages", "my latest messages", "check my messages"], "Your messages", "macOS keeps messages private from other apps, so OSBox can't read them for you: they're open in Messages now. To send one, say “text Sam I'm on my way”.", "app:Messages"),
    (&["recent calls", "who called me", "missed calls", "call history", "who called", "missed call"], "Recent calls", "Your recent and missed calls are in the FaceTime app (calls from your iPhone too, when “Calls from iPhone” is on). Click a name to call back, or say “call” and the name.", "app:FaceTime"),
    (&["my bookmarks", "show bookmarks", "safari bookmarks", "add a bookmark", "bookmark this"], "Bookmarks", "In Safari, press ⌥⌘B to see all bookmarks, or ⌘D to bookmark the page you're on. In Chrome: ⌥⌘B and ⌘D too.", "app:Safari"),
    (&["reading list", "read later"], "Reading List", "In Safari, press ⇧⌘D to add the page to your Reading List, and ⌃⌘2 to show it in the sidebar. It syncs to your iPhone and can be read offline.", "app:Safari"),
    (&["safari homepage", "change my homepage", "set my homepage", "change the homepage", "my home page"], "Homepage", "In Safari › Settings › General, type the address under Homepage, and set “New windows open with” to Homepage.", "app:Safari"),
    (&["slideshow", "slide show"], "Photo slideshow", "In Photos, select the pictures (or an album), then File › Play Slideshow, or File › Create › Slideshow to keep one with music. In Finder, select pictures and press ⌥Space to show them full screen.", "app:Photos"),
    (&["play the radio", "play radio", "radio station", "listen to the radio", "play a radio station"], "Radio", "In the Music app click Radio in the sidebar for Apple's live stations (Apple Music 1 is free), or Search for a station's name. Many stations also stream from their own websites.", "app:Music"),
    (&["world clock", "add a city to my clock", "add tokyo", "add london", "add new york", "add a time zone", "add a clock"], "World clock", "In the Clock app, click World Clock, then + and type the city. To just check a city's time, ask me: “what time is it in Tokyo”.", "app:Clock"),
    (&["sign a pdf", "sign this pdf", "sign a document", "sign this document", "add my signature", "electronic signature", "e-sign"], "Signing a PDF", "Open the PDF in Preview, click the pen-tip (Markup) button, then the signature button › Create Signature: sign on the trackpad or hold a signed paper up to the camera. Click the signature to place it, then ⌘S.", "app:Preview"),
    (&["notification sound", "alert sound", "alert volume", "change the beep", "change the alert", "warning sound"], "Alert sound", "Under Sound Effects choose the “Alert sound” and set “Alert volume”. Each app's own notification sounds are switched on or off in Notifications.", "com.apple.Sound-Settings.extension"),
    (&["rename these files", "rename many files", "rename all these files", "rename multiple files", "batch rename", "number these files"], "Renaming many files at once", "Select the files in Finder, right-click › Rename…. Choose Replace Text, Add Text, or Format (a name plus a number, like “Holiday 1, Holiday 2…”).", ""),
    (&["reminder list", "list in reminders", "new list in reminders"], "Reminder lists", "In Reminders, click “Add List” at the bottom left and name it. Then say “remind me to … ” and the reminder goes to your default list (Reminders › Settings).", "app:Reminders"),
    (&["recent apps in dock", "recent apps in the dock", "suggested apps in dock", "show suggested and recent apps"], "Recent apps in the Dock", "Turn on “Show suggested and recent apps in Dock”.", "com.apple.Desktop-Settings.extension"),
    (&["to the dock", "from the dock", "in the dock", "keep in dock", "pin to the dock", "pin an app"], "Adding and removing Dock apps", "To add an app, open it, then right-click its Dock icon › Options › Keep in Dock (or drag it from Applications onto the Dock). To remove one, drag its icon up off the Dock until “Remove” appears, and let go. The app itself stays installed.", ""),
    (&["encrypt my disk", "encrypt my mac", "filevault", "encrypt my drive", "encrypt the disk"], "FileVault (disk encryption)", "Turn on FileVault: everything on your disk is then encrypted, so a lost or stolen Mac's files can't be read without your password. Keep the recovery key it shows somewhere safe (not on this Mac).", "com.apple.settings.PrivacySecurity.extension"),
    (&["forget this wifi", "forget this network", "forget the network", "forget my wifi", "forget a wifi"], "Forgetting a Wi-Fi network", "Click ⋯ next to the network under “Known Networks” › Forget This Network. Or tell me its name: “forget the hotel wifi”.", "com.apple.wifi-settings-extension"),
    (&["reset my network", "reset network settings", "reset the network"], "Resetting the network", "First say “my internet isn't working”: OSBox checks each step and fixes what it can. If that doesn't help, forget the network here and join it again, and restart your router.", "com.apple.wifi-settings-extension"),
    (&["automatic dark mode", "dark mode at night", "dark mode automatically", "auto dark mode", "dark at night"], "Automatic dark mode", "Under Appearance choose Auto: your Mac turns dark at sunset and light in the morning. Or just say “turn on dark mode” / “turn off dark mode” any time.", "com.apple.Appearance-Settings.extension"),
    (&["new tab", "open a tab"], "New tab", "In any browser press ⌘T for a new tab, ⌘W to close it, ⇧⌘T to bring back the one you just closed. To open a site directly, say “open youtube.com”.", ""),
    (&["show battery percentage", "battery percentage in the menu bar", "battery percent in the menu bar"], "Battery percentage", "Under Battery, turn on “Show Percentage”. Or ask me any time: “how much battery do I have”.", "com.apple.ControlCenter-Settings.extension"),
    (&["copy a screenshot to the clipboard", "screenshot to the clipboard", "screenshot to clipboard", "screenshot without saving"], "Screenshot to the clipboard", "Hold Control while taking it: ⌃⇧⌘4 copies the area you drag (⌃⇧⌘3 the whole screen) without saving a file. Then ⌘V pastes it into a message or document.", ""),
    (&["crop this photo", "crop a photo", "crop this picture", "crop an image", "crop this image", "crop a picture"], "Cropping a picture", "Open it in Preview, drag a box over the part to keep, then press ⌘K (Tools › Crop) and ⌘S. In Photos: Edit › Crop.", "app:Preview"),
    (&["remove the background", "remove background", "cut out the background", "background removal"], "Removing a background", "In Finder, right-click the picture › Quick Actions › Remove Background: a copy without the background appears next to it. In Preview: Tools › Remove Background.", ""),
    (&["trim this video", "trim a video", "cut this video", "shorten this video", "cut a video"], "Trimming a video", "Open the video in QuickTime Player, press ⌘T, drag the yellow handles to the part you want, click Trim, then File › Save. To make it smaller for sending, say “make this video smaller”.", "app:QuickTime Player"),
    (&["make a gif", "gif from this video", "create a gif", "turn this into a gif", "convert to gif"], "Making a GIF", "macOS has no built-in GIF maker. In Photos, a Live Photo can be set to Loop or Bounce and exported (File › Export › Export GIF). For a video clip, apps like Gifski (free, App Store) do it well.", ""),
    (&["scan a qr code", "read a qr code", "scan this qr", "qr code scanner", "scan the qr"], "Scanning a QR code", "Point your iPhone's camera at it. On the Mac, open a picture of the code in Preview: Live Text recognises it, and right-clicking the code opens its link.", ""),
    (&["shorten this link", "shorten a link", "short link", "shorten a url", "shorten this url"], "Shortening a link", "Link shorteners are online services, and OSBox works offline. Paste the link into one such as bit.ly or tinyurl.com in your browser.", ""),
    (&["disconnect my headphones", "disconnect my airpods", "disconnect bluetooth", "disconnect the speaker", "disconnect my mouse"], "Disconnecting a Bluetooth device", "Right-click the device under “My Devices” › Disconnect. It stays paired, so it reconnects next time with one click. To turn off Bluetooth altogether, say “turn bluetooth off”.", "com.apple.BluetoothSettings"),
    (&["block a website", "block websites", "unblock a website", "block youtube", "block adult", "content filter", "parental controls", "parental control", "limit time on", "limit my time", "app limits", "downtime", "screen time", "time did i spend", "time spent on my mac", "how long have i used", "usage time"], "Screen Time", "Screen Time shows how long you've used each app and website, sets daily limits, blocks websites (Content & Privacy › limit adult websites, or add specific sites) and sets Downtime. For a child, set it up on their own account.", "com.apple.Screen-Time-Settings.extension"),
    (&["delete a user", "remove a user", "delete an account", "remove an account", "make me an admin", "make someone an admin", "make an admin", "admin rights", "administrator rights", "auto login", "automatic login", "log in automatically"], "Users & Groups", "Click ⓘ next to an account to delete it or to “Allow this user to administer this computer”. “Automatically log in as” is at the bottom (it's off while FileVault is on). macOS asks for an admin password.", "com.apple.Users-Groups-Settings.extension"),
    (&["reset the smc", "reset smc", "reset nvram", "reset pram", "reset the nvram", "reset the pram"], "SMC and NVRAM resets", "On a Mac with Apple silicon (M1 and later) there's nothing to reset: shut down, wait 30 seconds, and start again. On older Intel Macs, see Apple's guide “Reset the SMC of your Mac”. Say “what Mac do I have” to check yours.", ""),
    (&["sell my mac", "selling my mac", "give away my mac", "before selling", "trade in my mac", "get my mac ready to sell"], "Getting ready to sell your Mac", "1. Back up: “back up my Mac now”. 2. Sign out of iCloud (your name in System Settings › Sign Out) and of Messages. 3. On this page choose Erase All Content and Settings: it wipes everything and removes Find My.", "com.apple.Transfer-Reset-Settings.extension"),
    (&["transfer to a new mac", "move to a new mac", "migration assistant", "set up my new mac", "copy everything to my new mac", "new mac setup", "transfer my files to"], "Moving to a new Mac", "Open Migration Assistant on both Macs (or choose it during the new Mac's setup), keep them close and on the same Wi-Fi, and pick “From a Mac”. It copies your apps, files, accounts and settings. A Time Machine backup works as the source too.", "app:Migration Assistant"),
    (&["universal control", "use my ipad with my mac", "continuity camera", "iphone as a webcam", "iphone as webcam", "iphone as a camera", "unlock my mac with my watch", "unlock with my apple watch", "apple watch unlock"], "Your iPhone, iPad and Watch with your Mac", "These work when all devices use the same Apple Account with Wi-Fi and Bluetooth on. Universal Control: push the pointer past the screen edge onto the iPad. Continuity Camera: put the iPhone near the Mac and pick it as the camera in FaceTime or Zoom. Watch unlock and Apple Pay: turn them on here.", "com.apple.Touch-ID-Settings.extension"),
    (&["voice control", "control my mac with my voice", "control mac by voice"], "Voice Control", "Turn on Voice Control to use the whole Mac by speaking: “open Safari”, “click Done”, “scroll down”. Say “show numbers” to click anything by its number.", "x-apple.systempreferences:com.apple.Accessibility-Settings.extension?VoiceControl"),
    (&["invert colors", "invert colours", "grayscale", "greyscale", "black and white screen", "color filters", "colour filters", "colorblind", "colour blind", "color blind"], "Colour filters", "Under Display, turn on Invert Colours, or Colour Filters (grayscale, or filters for colour blindness). Turn them off the same way.", "x-apple.systempreferences:com.apple.Accessibility-Settings.extension?Display"),
    (&["hover text", "sticky keys", "slow keys", "mouse keys", "on screen keyboard", "onscreen keyboard", "accessibility keyboard", "virtual keyboard"], "Keyboard accessibility", "Under Keyboard: Sticky Keys (press ⌘, ⇧… one at a time), Slow Keys and the Accessibility Keyboard (an on-screen keyboard). Hover Text is under Zoom; Mouse Keys under Pointer Control.", "x-apple.systempreferences:com.apple.Accessibility-Settings.extension?Keyboard"),
    (&["text size in safari", "bigger text in safari", "make websites bigger", "zoom websites"], "Bigger text on websites", "Press ⌘+ in Safari or Chrome to zoom the page and ⌘0 to reset it. To always zoom, open Safari › Settings › Websites › Page Zoom.", ""),
    (&["change the font size", "font size", "bigger font", "text size", "system font", "make text bold", "bold text", "larger text"], "Text size", "Under Display › Text size, drag the slider: Mail, Messages, Finder's sidebar and many other apps follow it. macOS doesn't let you change the system font. To make everything bigger, say “make everything bigger”.", "x-apple.systempreferences:com.apple.Accessibility-Settings.extension?Display"),
    (&["double click speed", "double-click speed", "click pressure", "force click", "silent click", "silent clicking", "click harder", "click softer", "ignore the trackpad", "trackpad when a mouse"], "Trackpad clicking", "Under Point & Click: “Click” sets how hard you press, “Force Click and haptic feedback” the deep press, and “Silent clicking” makes it quiet. Double-click speed and “Ignore built-in trackpad when mouse is present” are in Accessibility › Pointer Control.", "com.apple.Trackpad-Settings.extension"),
    (&["lock the screen after", "lock after", "require password after", "lock screen message", "message on the lock screen", "show a message when", "lock screen clock", "lock screen settings"], "Lock Screen", "Set “Require password after screen saver begins or display is turned off” and the screen saver and sleep timers. “Show message when locked” puts your text (a phone number, say) on the login screen.", "com.apple.Lock-Screen-Settings.extension"),
    (&["password hint", "forgot my password", "forgot my mac password", "forgotten my password", "can't remember my password", "dont remember my password"], "Forgotten Mac password", "Restart, and at the login screen click “?” (or enter a wrong password three times): you can reset it with your Apple Account. If you're logged in now, change it in Users & Groups.", "com.apple.Users-Groups-Settings.extension"),
    (&["widget", "widgets"], "Widgets", "Right-click an empty spot on the desktop › Edit Widgets and drag widgets onto the desktop or into Notification Center; right-click a widget › Remove Widget to take it away. This page sets whether widgets show on the desktop.", "com.apple.Desktop-Settings.extension"),
    (&["allow notifications for", "notifications for mail", "turn on notifications for", "notifications from"], "Notifications for an app", "Click the app in the list, turn on “Allow notifications” and choose banners or alerts. To stop an app's notifications, say “turn off notifications for” and its name.", "com.apple.Notifications-Settings.extension"),
    (&["driving focus", "sleep focus", "work focus", "personal focus", "focus status", "set a bedtime", "wind down", "bedtime"], "Focus modes", "Click a Focus (Sleep, Work, Driving…) to choose who and which apps may notify you, and set a schedule (bedtime goes in Sleep). “Share Focus status” lets Messages show that you have notifications silenced.", "com.apple.Focus-Settings.extension"),
    (&["organize my apps", "organise my apps", "apps in a folder", "folder of apps", "rearrange my apps", "launchpad folder"], "Organising apps", "Open Launchpad (the grid icon in the Dock, or pinch with four fingers), drag one app onto another to make a folder, and hold an icon until they wiggle to move them.", "app:Launchpad"),
    (&["redo"], "Redo", "Press ⇧⌘Z (Shift-Command-Z) to redo what ⌘Z undid. To reverse a change OSBox made, say “undo”.", ""),
    (&["what app opens this", "which app opens this", "what opens this file", "change what opens"], "Which app opens a file", "Select the file in Finder and press ⌘I: “Open with” shows the app. Pick another and click “Change All…” to use it for every file of that kind, or say “always open PDFs with Preview”.", ""),
    (&["print my calendar", "print the calendar", "print in black and white", "black and white print", "print two pages", "pages per sheet", "print in grayscale", "print in greyscale"], "Print options", "Press ⌘P and click Show Details: Black & White, pages per sheet (Layout), two-sided and paper size are there. In Calendar, File › Print prints a day, week or month.", ""),
    (&["send this file by messages", "send a file by message", "text this file", "send this file to someone", "share this file with"], "Sending a file", "Right-click the file in Finder › Share › Messages (or Mail, or AirDrop). Or say “email this file to Sam” or “AirDrop this to my iPhone”.", ""),
    (&["upload this file to icloud", "put this in icloud", "save to icloud", "move to icloud", "download this file again", "redownload", "cloud icon"], "iCloud Drive files", "Drag the file into iCloud Drive in Finder's sidebar to upload it. A cloud icon means it lives only in iCloud: click it, or double-click the file, to download it again.", ""),
    (&["is this app safe", "check if a file is safe", "is this file safe", "is it a virus", "is this a virus", "is this download safe"], "Is it safe?", "macOS checks every downloaded app for known malware and Apple's approval before it first opens. Say “where did this app come from” to see who made it and where it was downloaded from, and “check my security” for the overall picture. Never open an app someone pressured you to install.", ""),
    (&["gatekeeper", "allow apps from anywhere", "apps from anywhere", "unidentified developers"], "Allowing apps", "Under Security, keep “Allow applications from” on “App Store and identified developers”. For one app you trust that macOS blocked, click “Open Anyway” here after trying to open it, or say “I can't open an app”.", "com.apple.settings.PrivacySecurity.extension"),
    (&["location services", "see my location", "know my location", "using my location", "track my location"], "Location Services", "Turn Location Services off entirely or per app, and see which apps used your location recently (the arrow icon).", "x-apple.systempreferences:com.apple.preference.security?Privacy_LocationServices"),
    (&["analytics", "sharing with apple", "share data with apple", "diagnostics", "personalized ads", "personalised ads"], "Analytics & ads", "Turn off “Share Mac Analytics” and the other sharing switches. Apple Advertising, further down Privacy & Security, turns off personalised ads.", "x-apple.systempreferences:com.apple.preference.security?Privacy_Analytics"),
    (&["lockdown mode"], "Lockdown Mode", "Lockdown Mode is extreme protection for people who may be targeted by sophisticated attacks (journalists, activists); it turns off many features. It's at the bottom of Privacy & Security.", "com.apple.settings.PrivacySecurity.extension"),
    (&["advanced data protection", "hide my email", "two factor", "2fa", "two-factor", "recovery contact", "legacy contact", "recovery key", "account recovery"], "Apple Account security", "Click your name › Sign-In & Security for two-factor authentication, Recovery Contacts, Legacy Contact and Advanced Data Protection. iCloud › Hide My Email makes throwaway email addresses.", "com.apple.systempreferences.AppleIDSettings"),
    (&["sign out of icloud", "log out of icloud", "change my apple id", "show my apple id", "my apple id", "apple account", "icloud storage am i using", "icloud storage used", "upgrade icloud", "more icloud storage", "buy more icloud", "family sharing", "add my family"], "Your Apple Account", "Click your name at the top: your Apple Account email, iCloud storage (Manage… to upgrade), Family, and Sign Out at the bottom. Say “how much iCloud space do I have” to check from here.", "com.apple.systempreferences.AppleIDSettings"),
    (&["subscriptions", "cancel a subscription", "my purchases", "show my purchases", "redeem a gift card", "gift card", "refund", "app store account"], "App Store account", "In the App Store, click your name at the bottom left: Account Settings › Subscriptions › Manage cancels one, “Redeem Gift Card” is at the top, and your purchases are below. For refunds: reportaproblem.apple.com.", "app:App Store"),
    (&["screenshot thumbnail", "floating thumbnail", "screenshot timer", "screenshot in 5 seconds", "screenshot in 10 seconds", "delayed screenshot", "screenshot with a timer"], "Screenshot options", "Press ⇧⌘5 and click Options: Timer (5 or 10 seconds), “Show Floating Thumbnail”, where to save, and whether to include the pointer. The choices stick for next time.", ""),
    (&["pdf to word"], "PDF to Word", "macOS can't turn a PDF into an editable Word document by itself. Two ways: open the PDF in Microsoft Word (File › Open: Word converts it), or open it in Preview, select the text (⌘A), copy it and paste it into Pages or Word. For a scanned PDF, say “extract text from this image” first.", "app:Preview"),
    (&["dictate", "dictation", "voice typing", "talk instead of typing", "speak to type"], "Dictation", "Press the microphone key (F5) or Control twice and speak; press it again to stop. Turn Dictation on here first. It works in any text box, offline on Apple silicon.", "com.apple.Keyboard-Settings.extension"),
];

/// Hand-written guides whose topic Apple's Mac User Guide covers exactly: their
/// answer shows Apple's steps (checked by hand; a score alone mixed up topics such
/// as "Text size" and "Format documents").
const GUIDE_APPLE: &[(&str, &str)] = &[
    ("Live Captions", "Use Live Captions"),
    ("Reduce Motion", "Customize onscreen motion on Mac"),
    ("Screen sleep time", "Set your Mac to go to sleep after inactivity"),
    ("Minimising windows", "Maximize or minimize app windows"),
    ("Side-by-side windows", "Tile a window by dragging it to the edge of the screen"),
    ("Full screen", "Use apps in full screen on Mac"),
    ("Desktops (Spaces)", "Move between spaces"),
    ("Control Center", "Use Control Center"),
    ("Notification Center", "Open or close Notification Center on your Mac"),
    ("Hiding the menu bar", "General options"),
    ("The menu bar clock", "Menu Bar Controls"),
    ("Date & Time", "Set the date and time automatically on your Mac"),
    ("Siri", "Turn off Siri"),
    ("Touch ID", "Set up Touch ID"),
    ("Your picture", "Change your login picture on Mac"),
    ("Find My Mac", "Set up Find My Mac"),
    ("Airplane mode", "Turn off Wi-Fi and Bluetooth"),
    ("Restoring from Time Machine", "Restore items backed up with Time Machine on Mac"),
    ("iCloud", "Set up iCloud Drive"),
    ("Double-sided printing", "Print a document"),
    ("Keyboard light", "Manually adjust keyboard backlighting or turn it off"),
    ("Desktop Stacks", "Turn on desktop stacks"),
    ("Bookmarks", "Tabs and bookmarks"),
    ("Renaming many files at once", "Rename multiple items"),
    ("Adding and removing Dock apps", "Add, remove, or rearrange Dock items"),
    ("FileVault (disk encryption)", "Protect data on your Mac with FileVault"),
    ("Resetting the network", "Reset a Wi-Fi network"),
    ("Automatic dark mode", "Use a light or dark appearance on your Mac"),
    ("New tab", "Tabs and bookmarks"),
    ("Battery percentage", "Show the percentage of battery charge in the menu bar"),
    ("Screenshot to the clipboard", "Take pictures using keyboard shortcuts"),
    ("Disconnecting a Bluetooth device", "Disconnect a Bluetooth device"),
    ("Screen Time", "Block or allow access to built-in apps or features"),
    ("Users & Groups", "Delete a user or group on Mac"),
    ("Moving to a new Mac", "Before you begin"),
    ("Your iPhone, iPad and Watch with your Mac", "Turn off Universal Control"),
    ("Voice Control", "Control your Mac with your voice"),
    ("Colour filters", "Invert colors"),
    ("Keyboard accessibility", "Show a larger version of text, colors, or typing"),
    ("Trackpad clicking", "Change double-click and scrolling speed"),
    ("Lock Screen", "Change Lock Screen settings on Mac"),
    ("Notifications for an app", "Change notification settings for apps"),
    ("iCloud Drive files", "Add files to folders"),
    ("Allowing apps", "Protect your Mac from malware"),
    ("Location Services", "Turn off Location Services"),
    ("Analytics & ads", "Choose whether to share analytics information"),
    ("Apple Account security", "Set up your Apple Account sign-in and security information on Mac"),
    ("Your Apple Account", "Sign in to or out of your Apple Account on Mac"),
    ("Screenshot options", "Take pictures or screen recordings using Screenshot"),
    ("Dictation", "Dictate text"),
];

fn words_after<'a>(r: &'a Req, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(at) = r.s.find(&format!(" {k} ")) {
            let rest = r.s[at + k.len() + 2..].trim();
            if !rest.is_empty() {
                return Some(rest.to_string());
            }
        }
    }
    None
}

/// "at 11pm", "7am", "at 6:30", "23:00" → (hour, minute).
fn time_in(r: &Req) -> Option<(u32, u32)> {
    // The calendar's clock reader works on the typed text ("10:30pm", "6:45 am").
    if let Some((h, m)) = super::apps::parse_time(&super::apps::toks(&r.raw)) {
        return Some((h as u32, m as u32));
    }
    for (i, w) in r.w.iter().enumerate() {
        let (num, mer) = if let Some(n) = w.strip_suffix("pm") { (n, Some(true)) } else if let Some(n) = w.strip_suffix("am") { (n, Some(false)) } else { (w.as_str(), None) };
        let mer = mer.or_else(|| match r.w.get(i + 1).map(String::as_str) {
            Some("pm" | "p.m") => Some(true),
            Some("am" | "a.m") => Some(false),
            _ => None,
        });
        let (h, m) = match num.split_once(':') {
            Some((h, m)) => (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?),
            None => match num.parse::<u32>() {
                Ok(h) => (h, 0),
                Err(_) => continue,
            },
        };
        if mer.is_none() && !num.contains(':') && !(i > 0 && r.w[i - 1] == "at") {
            continue;
        }
        let h = match mer {
            Some(true) if h < 12 => h + 12,
            Some(false) if h == 12 => 0,
            _ => h,
        };
        if h < 24 && m < 60 {
            return Some((h, m));
        }
    }
    None
}

pub fn route(r: &Req) -> Option<Act> {
    let s = r.s.trim();
    let e = |a: Action| Some(Act::Everyday(a));
    let first = r.w.first().map(String::as_str).unwrap_or("");

    // ----- The folder you're in (for `o` in a terminal; Finder's folder in the app) -----
    let here = r.any_ph(&["here", "this folder", "the current folder", "current folder", "this directory", "current directory", "in here"]);
    if (r.any(&["folder", "directory"]) && r.any_ph(&["am i in", "is this", "current folder", "current directory"]) && r.any(&["what", "which", "where", "show"])) && !r.any(&["parent", "up", "size", "big"]) {
        return e(Action::WhereAmI);
    }
    if r.any_ph(&["copy the path of this folder", "copy this folder's path", "copy the folder path", "copy the current path", "copy the path of the current folder", "copy the path here", "copy this path"]) {
        return Some(Act::Storage(super::storage::Action::CopyPath(super::storage::Target::Folder(super::Place::Here))));
    }
    if r.any_ph(&["how many files", "count the files", "number of files", "count files"]) {
        let place = super::router::place(r, &["in"]).unwrap_or(super::Place::Here);
        return Some(Act::ListFolder(place));
    }
    if here && r.any(&["finder"]) && r.any(&["show", "open", "reveal"]) {
        return Some(Act::OpenFolder(super::Place::Here));
    }
    // "find a file here called notes", "is there a file called config.json here",
    // "search this folder for invoice": a file-name search in this folder.
    // (Not for the rewritten form itself, which the file search handles.)
    if here && !r.starts("find files named") && r.any(&["file", "files", "search", "find", "look"]) && !r.any(&["mention", "mentions", "mentioning", "containing", "contain", "contains", "say", "says"]) {
        let name = words_after(r, &["called", "named", "for"]).map(|n| n.split(" here").next().unwrap_or(&n).split(" in this").next().unwrap_or(&n).trim().to_string());
        if let Some(name) = name.filter(|n| !n.is_empty() && n.split_whitespace().count() <= 4) {
            if let Some(super::Routed::Act(a)) = super::router::route(&format!("find files named {name} in this folder")) {
                return Some(a);
            }
        }
    }
    if here && r.any_ph(&["mention", "mentions", "mentioning", "containing", "that say"]) {
        if let Some(text) = words_after(r, &["mention", "mentions", "mentioning", "containing", "say"]) {
            let text = text.trim_end_matches(" here").to_string();
            return Some(Act::Storage(super::storage::Action::FindText { text, kind: None, place: Some(super::Place::Here) }));
        }
    }
    if matches!(s, "list my downloads" | "list downloads" | "list my desktop" | "list my documents" | "what's in my downloads" | "whats in my downloads") {
        let folder = if r.has("desktop") { "Desktop" } else if r.has("documents") { "Documents" } else { "Downloads" };
        return Some(Act::ListFolder(super::Place::Path(dirs::home_dir().unwrap_or_default().join(folder))));
    }
    if matches!(s, "where are my downloads" | "where is my downloads folder" | "where's my downloads folder" | "where do my downloads go" | "open my downloads") {
        return Some(Act::OpenFolder(super::Place::Path(dirs::home_dir().unwrap_or_default().join("Downloads"))));
    }
    if let Some(color) = ["red", "orange", "yellow", "green", "blue", "purple", "gray", "grey"].iter().find(|c| r.has(c)) {
        if r.any(&["files", "tagged", "tag"]) && r.any(&["show", "find", "my", "list", "which"]) && !r.any(&["make", "tag this", "color this", "colour"]) {
            let mut c = color.to_string();
            c[..1].make_ascii_uppercase();
            return Some(Act::Storage(super::storage::Action::FindTag(if c == "Grey" { "Gray".into() } else { c })));
        }
    }
    // Terminal commands that only make sense in your own shell.
    if first == "cd" || matches!(s, "go up a folder" | "go up one folder" | "go to the parent folder" | "go up a directory" | "go up one level") {
        let cmd = if first == "cd" { r.raw.trim().to_string() } else { "cd ..".to_string() };
        return Some(Act::Shell(super::shell::ShellAct::Explain(cmd)));
    }
    if r.ph("parent folder") && r.any(&["what's", "what", "list", "show", "inside"]) {
        return Some(Act::ListFolder(super::Place::Path(std::path::PathBuf::from(".."))));
    }

    // Commands typed straight in: they run (after a preview), or are explained when
    // they only make sense in your own shell ("export" sets a variable there).
    if matches!(first, "mkdir" | "killall" | "touch") && r.w.len() >= 2 && !r.raw.contains('?') && r.w.len() <= 6 {
        return Some(Act::Shell(super::shell::ShellAct::Run(r.raw.trim().to_string())));
    }
    if first == "export" && r.raw.contains('=') {
        return Some(Act::Shell(super::shell::ShellAct::Explain(r.raw.trim().to_string())));
    }
    let pdf_pos = r.w.iter().position(|w| w == "pdf");
    let word_pos = r.w.iter().position(|w| w == "word" || w == "docx");
    let pdf_output = r.any_ph(&["pdf should be the output", "destination is pdf", "output is pdf", "create a pdf"]);
    let word_output = match (pdf_pos, word_pos) {
        (Some(p), Some(w)) => !pdf_output && ((p < w && r.any(&["editable", "rebuild", "must", "convert", "destination"])) || (r.has("editable") && r.has("from"))),
        _ => false,
    };
    if r.any_ph(&["pdf to word", "pdf into word", "pdf to a word", "pdf to docx", "pdf into a word", "pdf to an editable", "edit a pdf in word"]) || word_output {
        return GUIDES.iter().position(|g| g.1 == "PDF to Word").map(|i| Act::Everyday(Action::Guide(i)));
    }
    if pdf_output && word_pos.is_some() {
        if let Some(a) = super::media::route(r) {
            return Some(Act::Media(a));
        }
        // These forms explicitly describe a selected document, not a path slot.
        if r.any(&["this", "selected", "source"]) && !r.raw.contains('/') {
            return Some(Act::Media(super::media::Action::DocToPdf(super::media::Src::Selected)));
        }
    }
    if r.has("screenshots") && r.any(&["save", "store", "put", "go"]) {
        if let Some(fmt) = ["jpg", "jpeg", "png", "pdf", "heic", "tiff"].iter().find(|f| r.has(f)) {
            return Some(Act::Settings(super::settings::Action::ScreenshotFormat(Some(fmt.replace("jpeg", "jpg")))));
        }
        if r.any(&["folder", "different", "somewhere", "location", "desktop", "documents"]) {
            return Some(Act::Settings(super::settings::Action::ScreenshotFolder(None)));
        }
    }
    if r.any(&["login", "sign-in", "signin"]) && r.any(&["page", "screen", "portal"]) && r.any(&["wifi", "hotel", "airport", "cafe", "network"]) {
        return Some(Act::Network(super::network::Action::CaptivePage));
    }
    if r.ph("by default") && r.raw.contains(" in ") && r.any(&["open", "opens"]) {
        if let Some(super::Routed::Act(a)) = super::router::route(&r.raw.replacen(" in ", " with ", 1)) {
            return Some(a);
        }
    }

    // ----- Corrections of routes that went to the wrong place -----
    if matches!(s, "open music" | "open the music app" | "open apple music" | "launch music") {
        return Some(Act::OpenApp("music".into()));
    }
    if matches!(s, "open a new finder window" | "new finder window" | "open finder" | "open a finder window") || (r.any_ph(&["finder window", "file browser window"]) && r.any(&["new", "second", "another"])) {
        return e(Action::NewFinderWindow);
    }
    if matches!(s, "skip" | "skip it" | "next" | "next one please") {
        return Some(Act::Apps(apps::Action::Media(apps::MediaKey::Next)));
    }
    if r.any_ph(&["turn the music up", "music louder", "turn up the music", "louder music"]) {
        return Some(Act::VolumeSet(super::Level::Up(10)));
    }
    if r.any_ph(&["turn the music down", "music quieter", "turn down the music"]) {
        return Some(Act::VolumeSet(super::Level::Down(10)));
    }
    let to = |a: Act| Some(a);
    if r.any_ph(&["how much memory is used", "memory used", "how much ram is used", "ram usage"]) {
        return to(Act::System(super::system::Action::MemoryStorage));
    }
    if r.any_ph(&["cpu temperature", "how hot is my mac", "mac temperature", "processor temperature"]) {
        return to(Act::System(super::system::Action::Heat));
    }
    if r.any_ph(&["connect to a tv", "connect to my tv", "mirror to apple tv", "mirror to my tv", "show my screen on the tv", "put my mac on the tv"]) {
        return to(Act::Apps(apps::Action::AirPlay));
    }
    if matches!(s, "what devices are connected" | "what's connected" | "what is connected" | "connected devices" | "show connected devices") {
        return to(Act::Network(super::network::Action::BluetoothDevices));
    }
    if r.any_ph(&["put this file back", "put back the file"])
        || matches!(s, "put it back" | "put that back")
        || (r.any_ph(&["put it back", "put that back"]) && r.any(&["trash", "file", "folder"])) {
        return to(Act::Storage(super::storage::Action::PutBack));
    }
    if r.any_ph(&["copy this file path", "copy the file path", "copy the path of this", "copy file path", "copy this path"]) {
        return to(Act::Storage(super::storage::Action::CopyPath(super::storage::Target::Selection)));
    }
    if r.any_ph(&["file i was just working on", "file i was working on", "last file i worked on", "what was i just working on"]) {
        return to(Act::Storage(super::storage::Action::RecentlyUsed));
    }
    if matches!(s, "email this file" | "email this" | "mail this file" | "send this file by email" | "email these files") {
        return to(Act::Apps(apps::Action::EmailFile { file: None, to: None }));
    }
    if let Some(app) = s.strip_prefix("open with ").or_else(|| s.strip_prefix("open this with ")).or_else(|| s.strip_prefix("open it with ")) {
        return to(Act::Storage(super::storage::Action::OpenWith(super::storage::Target::Selection, app.trim().to_string())));
    }
    if r.any_ph(&["biggest folder", "largest folder", "biggest folders", "largest folders", "what folders are biggest"]) {
        return to(Act::Storage(super::storage::Action::SpaceHogs));
    }
    if matches!(s, "night mode" | "turn on night mode" | "night mode on") {
        return to(Act::Settings(super::settings::Action::NightShift(super::settings::Sw::On)));
    }
    if r.any_ph(&["zoom in on the screen", "magnify the screen", "zoom the screen", "screen zoom"]) {
        return to(Act::Settings(super::settings::Action::Guide(super::settings::Guide::Zoom)));
    }
    if r.any_ph(&["remove line breaks", "join the lines", "make my clipboard one line", "clipboard on one line", "remove the line breaks", "remove newlines", "put it on one line"]) {
        return e(Action::ClipboardOneLine);
    }
    if r.any_ph(&["copy today's date", "copy todays date", "copy the date", "copy the current date", "type the date", "type today's date", "paste the date", "paste today's date", "insert the date", "insert today's date"]) {
        return e(Action::CopyDate);
    }
    if r.any_ph(&["open the link on my clipboard", "open the copied link", "open the link i copied", "open the link i just copied", "open copied link", "open the url i copied", "open the link in my clipboard"]) {
        return e(Action::OpenClipboardLink);
    }
    if r.any_ph(&["record a video of myself", "take a photo with the camera", "take a selfie", "take a picture of myself", "take a photo of myself", "record myself", "use my camera", "open the camera", "open my camera", "photo booth"]) && !r.any(&["which", "apps", "who", "allow", "access", "can't", "cant", "cannot", "won't", "wont", "why", "talking", "voice", "audio"] ) {
        return Some(Act::OpenApp("photo booth".into()));
    }
    // "convert 72 fahrenheit to celsius": a conversion, not the units setting.
    if first == "convert" && r.w.iter().any(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit())) {
        if let Some(m) = super::media::route(r) {
            return Some(Act::Media(m));
        }
    }
    if r.any_ph(&["start reading my book", "read my book", "open my book", "continue my book"]) {
        return Some(Act::OpenApp("books".into()));
    }
    if r.any_ph(&["play a podcast", "play my podcast", "play podcasts", "listen to a podcast"]) {
        return Some(Act::OpenApp("podcasts".into()));
    }
    if r.any_ph(&["play my liked songs", "play my favorite songs", "play my favourite songs", "play my favorites", "play my favourites", "play my loved songs"]) {
        return Some(Act::Apps(apps::Action::PlayPlaylist("Favo".into())));
    }
    if r.any_ph(&["where are my airpods", "find my airpods", "lost my airpods", "play a sound on my iphone", "ring my iphone", "find my iphone", "where is my ipad", "find my ipad", "find my watch"]) {
        return Some(Act::Network(super::network::Action::FindMy));
    }
    if (r.any(&["connect", "pair"]) && r.any(&["airpods", "headphones", "mouse", "keyboard", "trackpad", "speaker", "speakers", "beats", "earbuds", "controller"])) && !r.any(&["won't", "wont", "can't", "cant", "isn't", "keeps", "usb", "recovery"]) {
        return Some(Act::Network(super::network::Action::BluetoothRepair));
    }
    if r.any_ph(&["what's due today", "whats due today", "what is due today", "due today", "my to do list", "my todo list", "my to-do list", "what do i need to do today"]) {
        return Some(Act::Apps(apps::Action::ShowReminders));
    }
    if matches!(s, "show my week" | "my week" | "what's my week like" | "whats my week like" | "this week's schedule" | "what's on this week" | "what am i doing this week") {
        return Some(Act::Work(super::work::Action::Week));
    }
    // "zoom can't share my screen", "why can't zoom use my camera": its permission.
    if r.any(&["can't", "cant", "cannot", "won't", "wont"]) && !r.any(&["i", "me"]) {
        let perm = if r.any_ph(&["share my screen", "share the screen", "share screen", "screen share", "record my screen", "see my screen"]) { Some(0) } else if r.any(&["camera", "webcam", "video"]) { Some(1) } else if r.any(&["microphone", "mic", "hear me"]) { Some(2) } else { None };
        if let Some(perm) = perm {
            return Some(Act::Settings(super::settings::Action::PrivacyPage { perm, app: None }));
        }
    }
    if r.any_ph(&["check my passwords", "review my passwords", "check my saved passwords"]) {
        return Some(Act::System(super::system::Action::SavedPasswords));
    }
    if r.any_ph(&["which apps can use my camera", "apps can use my camera", "which apps use my camera", "apps with camera access", "who can use my camera"]) {
        return Some(Act::Settings(super::settings::Action::PrivacyPage { perm: 1, app: None }));
    }
    if r.any_ph(&["which apps can use my microphone", "apps can use my microphone", "apps with microphone access"]) {
        return Some(Act::Settings(super::settings::Action::PrivacyPage { perm: 2, app: None }));
    }
    if r.any_ph(&["netflix password", "amazon password", "password for", "my password for", "saved password for"]) && !r.any(&["wifi", "wi-fi", "make", "generate", "new"]) {
        return Some(Act::System(super::system::Action::SavedPasswords));
    }
    if r.any_ph(&["how many ounces in a cup", "ounces in a cup"]) {
        return Some(Act::Media(super::media::Action::ConvertUnits(1.0, "cup".into(), "fl oz".into())));
    }
    if r.starts("make a note called") || r.starts("create a note called") || r.starts("new note called") || r.starts("make a note named") {
        let title = words_after(r, &["called", "named"])?;
        return Some(Act::Apps(apps::Action::NewNote(title)));
    }
    if r.any_ph(&["search the web for", "search google for", "google", "search online for", "look up online", "search the internet for"]) && !r.any(&["drive", "docs", "chrome", "account", "calendar", "password", "photos", "down", "up", "working", "slow", "blocked"]) {
        let q = words_after(r, &["web for", "google for", "online for", "internet for", "google", "look up online"])?;
        let url = format!("https://www.google.com/search?q={}", q.split_whitespace().collect::<Vec<_>>().join("+"));
        return Some(Act::Apps(apps::Action::OpenWebsite(url)));
    }

    // ----- From Apple's guide: things OSBox can do itself -----
    if r.any(&["trash"]) && r.any_ph(&["warning", "warn me", "are you sure", "confirmation", "the message", "asks me", "ask me before", "stop asking"]) {
        let on = !r.any(&["stop", "turn off", "off", "don't", "dont", "no", "disable", "prevent", "without", "never", "remove"]) || r.any_ph(&["turn on", "bring back"]);
        return e(Action::TrashWarning(on));
    }
    if r.any(&["trash"]) && r.any_ph(&["30 days", "thirty days", "automatically", "auto empty", "auto-empty", "empty itself", "after a month", "on its own"]) {
        let on = !r.any_ph(&["stop", "turn off", "don't", "dont", "disable", "never"]);
        return e(Action::TrashAutoEmpty(on));
    }
    if r.any_ph(&["what woke", "woke my mac", "woke up my mac", "waking my mac", "wakes up by itself", "wakes up on its own", "keeps waking", "why did my mac wake", "why does my mac wake", "wake reason", "wakes itself"]) {
        return e(Action::WakeReasons);
    }
    if r.has("sleep") && r.any(&["won't", "wont", "doesn't", "doesnt", "isn't", "never", "not"]) && !r.any(&["display", "screen", "monitor", "iphone", "hard", "disk", "how", "settings"]) && !r.ph("go to sleep now") {
        return e(Action::SleepBlockers);
    }
    if r.any_ph(&["won't sleep", "wont sleep", "doesn't sleep", "doesnt sleep", "not going to sleep", "stops my mac from sleeping", "keeping my mac awake", "keeping it awake", "preventing sleep", "prevents sleep", "stay awake by itself", "never sleeps", "isn't sleeping", "wont go to sleep", "won't go to sleep"]) {
        return e(Action::SleepBlockers);
    }
    if r.any_ph(&["what ports", "which ports", "ports on my mac", "what's plugged in", "whats plugged in", "what is plugged in", "usb devices", "what's connected by usb", "plugged into my mac", "thunderbolt devices", "list usb"]) || (r.has("usb") && r.any(&["plugged", "connected", "ports"]) && super::router::question(r)) {
        return e(Action::Ports);
    }
    if r.any(&["view", "show"]) && r.any(&["finder", "folder", "window", "files"]) && !r.any(&["always", "default", "every", "all"]) {
        for (word, view) in [("icons", "icon"), ("icon", "icon"), ("list", "list"), ("columns", "column"), ("column", "column"), ("gallery", "gallery")] {
            let explicit_view = [format!("as a {word}"), format!("as {word}"), format!("in {word}"), format!("{word} view")].iter().any(|phrase| r.ph(phrase));
            let any_explicit = r.any_ph(&["as a list", "as list", "as icons", "in columns", "as columns", "in gallery", "as gallery", "list view", "icon view", "column view", "gallery view"]);
            if r.has(word) && (explicit_view || (!any_explicit && r.has("view"))) {
                return e(Action::FinderView(view));
            }
        }
    }
    if r.any(&["folders"]) && r.any_ph(&["first", "on top", "at the top", "before files", "above files"]) && r.any(&["sort", "sorting", "keep", "show", "put", "list"]) {
        return e(Action::FoldersFirst(!r.any(&["don't", "dont", "stop", "not"])));
    }
    if r.any_ph(&["time machine", "backup", "backups", "back up", "backed up"]) && r.any(&["exclude", "skip", "leave", "ignore", "don't", "dont", "stop", "include"]) && (r.any(&["folder", "file", "this", "these"]) || r.raw.contains('/')) && !r.any(&["when", "last", "status"]) {
        let exclude = !r.any(&["include", "start"]) || r.any(&["exclude", "skip", "ignore"]);
        let path = r.raw.split_whitespace().find(|w| w.starts_with('/') || w.starts_with("~/")).map(str::to_string);
        return e(Action::BackupExclude { path, exclude });
    }
    if r.any_ph(&["available to all users", "share with other users", "share this file with other users", "for everyone on this mac", "everyone who uses this mac", "other accounts on this mac", "shared folder", "users shared"]) {
        return e(Action::ShareWithUsers);
    }
    if matches!(s, "open siri" | "start siri" | "activate siri" | "talk to siri" | "hey siri" | "ask siri" | "launch siri") {
        return e(Action::OpenSiri);
    }

    // ----- New actions -----
    if matches!(s, "show my notes" | "list my notes" | "my notes" | "what notes do i have" | "show notes" | "recent notes" | "my recent notes") {
        return e(Action::NotesList);
    }
    if (first == "read" || r.starts("show me") || r.starts("what's in") || r.starts("open")) && r.has("note") {
        if r.any_ph(&["last note", "latest note", "newest note", "recent note"]) {
            return e(Action::NoteRead(None));
        }
        if let Some(i) = r.w.iter().position(|w| w == "note") {
            let name: Vec<&str> = r.w[..i].iter().map(String::as_str).skip_while(|w| matches!(*w, "read" | "show" | "me" | "open" | "what's" | "in" | "my" | "the")).collect();
            if !name.is_empty() && name.len() <= 4 {
                return e(Action::NoteRead(Some(name.join(" "))));
            }
        }
    }
    if matches!(first, "add" | "append" | "put" | "jot") && r.has("note") && r.any(&["to", "in"]) {
        // Keep note content as supplied, including words that also match guides.
        let words: Vec<&str> = r.raw.split_whitespace().collect();
        let note_at = words.iter().rposition(|w| w.trim_end_matches(['.', '!', '?']).eq_ignore_ascii_case("note"))?;
        let to = words[..note_at].iter().rposition(|w| w.eq_ignore_ascii_case("to") || w.eq_ignore_ascii_case("in"))?;
        let text = &words[1..to];
        let name: Vec<&str> = words[to + 1..note_at].iter().copied().filter(|w| !w.eq_ignore_ascii_case("my") && !w.eq_ignore_ascii_case("the")).collect();
        if !text.is_empty() && !name.is_empty() {
            return e(Action::NoteAppend { note: name.join(" "), text: text.join(" ") });
        }
    }
    if r.has("stopwatch") || r.any_ph(&["start timing", "start counting", "time how long"]) {
        if r.any(&["stop", "end", "pause", "finish"]) {
            return e(Action::Stopwatch(Watch::Stop));
        }
        if r.any(&["start", "begin", "timing", "counting", "time"]) && !r.any(&["how", "long", "show", "check"]) || r.any_ph(&["start timing", "start counting", "time how long"]) {
            return e(Action::Stopwatch(Watch::Start));
        }
        return e(Action::Stopwatch(Watch::Show));
    }
    if r.any_ph(&["how long has it been", "how long since i started", "check the stopwatch"]) {
        return e(Action::Stopwatch(Watch::Show));
    }
    // ("now" at the end is dropped as filler, so the raw text is checked too.)
    let from_now = r.raw.to_lowercase().contains("from now") || r.s.ends_with(" from ");
    if (from_now || r.any_ph(&["time will it be in", "what time will it be"]) || (r.any_ph(&["what time is it in"]) && r.any(&["minutes", "hours", "minute", "hour"]))) && r.any(&["minutes", "minute", "hours", "hour", "mins", "min", "hrs", "hr"]) {
        let mut mins = 0i64;
        for (i, w) in r.w.iter().enumerate() {
            let n: Option<f64> = w.parse().ok().or(match w.as_str() {
                "a" | "an" | "one" => Some(1.0),
                "two" => Some(2.0),
                "three" => Some(3.0),
                "half" => Some(0.5),
                _ => None,
            });
            if let (Some(n), Some(unit)) = (n, r.w.get(i + 1)) {
                if unit.starts_with("hour") || unit.starts_with("hr") {
                    mins += (n * 60.0) as i64;
                } else if unit.starts_with("min") {
                    mins += n as i64;
                }
            }
        }
        if mins > 0 {
            return e(Action::TimeFromNow(mins));
        }
    }
    if r.any_ph(&["how many photos", "how many pictures", "number of photos", "count my photos", "how many videos do i have"]) {
        return e(Action::PhotosCount);
    }
    if r.any(&["shuffle"]) && !r.any(&["off", "stop"]) {
        return e(Action::Shuffle);
    }
    if r.any_ph(&["like this song", "love this song", "favorite this song", "favourite this song", "i like this song", "heart this song", "add this song to my favorites", "add this song to my favourites"]) {
        return e(Action::LikeSong);
    }
    if r.any_ph(&["make a playlist", "create a playlist", "new playlist", "make a new playlist", "create a new playlist"]) {
        let name = words_after(r, &["called", "named"]).unwrap_or_else(|| "New Playlist".into());
        return e(Action::PlaylistNew(name));
    }
    if r.any_ph(&["add this song to", "add this to my", "add the song to", "add this track to", "put this song in", "add this song to a playlist"]) && r.any(&["playlist"]) || (r.any_ph(&["add this song to", "add this track to"]) && !r.any(&["favorites", "favourites"])) {
        let name = words_after(r, &["playlist called", "playlist named", "my", "to"]).map(|n| n.trim_end_matches(" playlist").trim_start_matches("a ").trim().to_string()).filter(|n| !n.is_empty() && n != "playlist");
        return match name {
            Some(n) => e(Action::PlaylistAdd(n)),
            None => Some(Act::Apps(apps::Action::NowPlaying)),
        };
    }
    if r.any_ph(&["new document", "create a document", "write a document", "make a document", "new word document", "new pages document", "write a letter", "new page document", "create a new document", "start a document", "blank document"]) {
        return e(Action::NewDocument(Doc::Text));
    }
    if r.any_ph(&["new spreadsheet", "create a spreadsheet", "make a spreadsheet", "new excel", "start a spreadsheet", "blank spreadsheet", "create a new spreadsheet"]) {
        return e(Action::NewDocument(Doc::Spreadsheet));
    }
    if r.any_ph(&["new presentation", "create a presentation", "make a presentation", "make slides", "new slideshow presentation", "new powerpoint", "create slides", "make a slide deck"]) {
        return e(Action::NewDocument(Doc::Presentation));
    }
    if (first == "spell" || r.starts("how do you spell") || r.starts("how do i spell") || r.starts("is it spelled") || r.starts("check the spelling of") || r.starts("how to spell")) && r.w.len() <= 6 {
        let word = r.w.last()?.trim_matches(|c: char| !c.is_alphabetic()).to_string();
        if word.len() >= 2 && !matches!(word.as_str(), "spell" | "it" | "correctly") && !r.has("voice") {
            return e(Action::Spell(word));
        }
    }
    if r.any_ph(&["hide desktop icons", "hide my desktop icons", "hide the desktop icons", "hide icons on the desktop", "hide everything on my desktop", "hide files on my desktop", "clean desktop for presentation", "hide my desktop files"]) {
        return e(Action::DesktopIcons(false));
    }
    if r.any_ph(&["show desktop icons", "show my desktop icons", "show the desktop icons", "show icons on the desktop", "bring back my desktop icons", "my desktop icons are gone", "desktop icons disappeared", "unhide desktop"]) {
        return e(Action::DesktopIcons(true));
    }
    if r.any_ph(&["show all windows", "show all my windows", "mission control", "see all windows", "see all my windows", "all open windows", "show every window"]) {
        return e(Action::AllWindows);
    }
    if r.any_ph(&["clear my downloads", "empty my downloads", "clean my downloads", "clean up my downloads", "clear the downloads folder", "empty the downloads folder", "delete everything in downloads", "delete everything in my downloads", "delete all my downloads", "clear downloads"]) {
        return e(Action::ClearDownloads);
    }
    let switched = r.any(&["switch", "turn"]) && r.any(&["mac", "computer", "laptop", "itself", "it"]) && r.any_ph(&["off at", "on at"]);
    if r.any(&["shut", "shutdown", "startup", "start", "turn", "wake", "power", "switch"]) && r.any(&["at", "schedule", "every", "tonight", "tomorrow"]) && (switched || r.any_ph(&["shut down at", "shutdown at", "turn off at", "power off at", "schedule shutdown", "schedule a shutdown", "shut down tonight", "schedule startup", "start up at", "startup at", "turn on at", "wake up at", "wake at", "schedule wake", "power on at"]) || r.ph("schedule a startup")) {
        let what = if r.any(&["shut", "shutdown", "off"]) { Power::Shutdown } else { Power::Startup };
        if let Some((hour, minute)) = time_in(r) {
            return e(Action::PowerSchedule { what, hour, minute });
        }
    }

    // ----- Guides -----
    if r.any(&["clip", "video"]) && r.any(&["trim", "chop", "cut", "shorten"]) && r.any(&["intro", "start", "ending", "end", "beginning"]) {
        return GUIDES.iter().position(|g| g.1 == "Trimming a video").map(|i| Act::Everyday(Action::Guide(i)));
    }
    // A concrete site has an approved, reversible hosts-file action. General
    // parental-control questions still use the Screen Time guide.
    if r.starts("block") || r.starts("unblock") {
        if let Some(a @ (super::network::Action::Block(_) | super::network::Action::Unblock(_))) = super::network::route(r) {
            return Some(Act::Network(a));
        }
    }
    // "why can't you turn on FileVault": a question about OSBox, answered elsewhere.
    if r.starts("why") || r.any_ph(&["can't you", "cant you", "can you not"]) {
        return None;
    }
    GUIDES
        .iter()
        .position(|g| g.0.iter().any(|k| r.ph(k)) && !GUIDE_NOT.iter().any(|(title, words)| *title == g.1 && r.any(words)))
        .map(Action::Guide)
        .map(Act::Everyday)
}

/// Words showing a request is about something else than a guide's phrase
/// ("show captions on videos" is a video's subtitles, not Live Captions; "new
/// desktop picture" is the wallpaper, not a new Space).
const GUIDE_NOT: &[(&str, &[&str])] = &[
    ("Live Captions", &["speak", "typed", "larger"]),
    ("Text size", &["document", "documents"]),
    ("Displays", &["ipad", "brighten", "universal"]),
    ("Full screen", &["sharing"]),
    ("Desktops (Spaces)", &["picture", "wallpaper", "background", "photo"]),
    ("Siri", &["voiceover", "child", "kids", "kid", "restrict", "block"]),
    ("Your picture", &["mail", "email", "contact", "contacts"]),
    ("iCloud", &["search"]),
    ("World clock", &["widget", "widgets"]),
    ("Adding and removing Dock apps", &["file", "files"]),
    ("Removing a background", &["object", "objects"]),
    ("Focus modes", &["mac", "computer"]),
    ("Redo", &["picture", "image", "style"]),
    ("Analytics & ads", &["recovery", "wireless", "wifi", "support"]),
    ("Dictation", &["command", "commands"]),
];

pub fn read_only(a: &Action) -> bool {
    matches!(a, Action::Guide(_) | Action::Apple(..) | Action::AppleChoices(_) | Action::WakeReasons | Action::SleepBlockers | Action::Ports | Action::OpenSiri | Action::WhereAmI | Action::NotesList | Action::NoteRead(_) | Action::TimeFromNow(_) | Action::PhotosCount | Action::Spell(_) | Action::AllWindows | Action::NewFinderWindow | Action::Stopwatch(Watch::Show))
}

pub fn say_it(a: &Action) -> Option<String> {
    Some(match a {
        Action::Guide(i) => GUIDES.get(*i)?.0.first()?.to_string(),
        Action::NotesList => "show my notes".into(),
        Action::NoteRead(None) => "read my last note".into(),
        Action::NoteRead(Some(n)) => format!("read my {n} note"),
        Action::NoteAppend { note, text } => format!("add {text} to my {note} note"),
        Action::Stopwatch(Watch::Start) => "start a stopwatch".into(),
        Action::Stopwatch(Watch::Stop) => "stop the stopwatch".into(),
        Action::Stopwatch(Watch::Show) => "check the stopwatch".into(),
        Action::TimeFromNow(m) => format!("what time is it {m} minutes from now"),
        Action::PhotosCount => "how many photos do I have".into(),
        Action::Shuffle => "shuffle my music".into(),
        Action::LikeSong => "like this song".into(),
        Action::PlaylistNew(n) => format!("make a playlist called {n}"),
        Action::PlaylistAdd(n) => format!("add this song to my {n} playlist"),
        Action::NewDocument(Doc::Text) => "create a new document".into(),
        Action::NewDocument(Doc::Spreadsheet) => "create a spreadsheet".into(),
        Action::NewDocument(Doc::Presentation) => "make a presentation".into(),
        Action::Spell(w) => format!("spell {w}"),
        Action::DesktopIcons(true) => "show desktop icons".into(),
        Action::DesktopIcons(false) => "hide desktop icons".into(),
        Action::AllWindows => "show all windows".into(),
        Action::NewFinderWindow => "open a new finder window".into(),
        Action::ClearDownloads => "clear my downloads".into(),
        Action::PowerSchedule { what: Power::Shutdown, hour, minute } => format!("shut down at {hour}:{minute:02}"),
        Action::PowerSchedule { what: Power::Startup, hour, minute } => format!("start up at {hour}:{minute:02}"),
        Action::ClipboardOneLine => "remove line breaks from my clipboard".into(),
        Action::CopyDate => "copy today's date".into(),
        Action::OpenClipboardLink => "open the link on my clipboard".into(),
        Action::Apple(i, _) => super::macguide::task(*i)?.task.to_lowercase(),
        Action::AppleChoices(list) => super::macguide::task(*list.first()?)?.task.to_lowercase(),
        Action::TrashWarning(true) => "warn me before emptying the trash".into(),
        Action::TrashWarning(false) => "stop the empty trash warning".into(),
        Action::TrashAutoEmpty(true) => "empty the trash automatically after 30 days".into(),
        Action::TrashAutoEmpty(false) => "stop emptying the trash automatically".into(),
        Action::WakeReasons => "what woke my mac".into(),
        Action::SleepBlockers => "why won't my mac sleep".into(),
        Action::Ports => "what's plugged into my mac".into(),
        Action::FinderView(v) => format!("show this folder as {v} view"),
        Action::FoldersFirst(on) => if *on { "keep folders on top".into() } else { "stop keeping folders on top".into() },
        Action::BackupExclude { exclude: true, .. } => "leave this folder out of time machine".into(),
        Action::BackupExclude { exclude: false, .. } => "include this folder in time machine again".into(),
        Action::ShareWithUsers => "make this file available to all users".into(),
        Action::OpenSiri => "open siri".into(),
        Action::WhereAmI => "what folder is this".into(),
    })
}

fn confirm(text: String, a: Action) -> Result<Outcome, String> {
    Ok(Outcome::Confirm { text, act: Act::Everyday(a) })
}

fn open_place(place: &str) -> bool {
    if place.is_empty() || !mac::windows_allowed() {
        return false;
    }
    match place.strip_prefix("app:") {
        Some(app) => mac::cmd("/usr/bin/open", &["-a", app]).is_ok(),
        None => mac::show_settings(place),
    }
}

/// First step: read-only actions run; changes return a preview.
pub fn start(a: Action, ctx: &Context) -> Result<Outcome, String> {
    match a {
        Action::NoteAppend { ref note, ref text } => confirm(format!("Add “{text}” to the end of your “{note}” note in Notes?"), a.clone()),
        Action::PlaylistNew(ref n) => confirm(format!("Make a new playlist called “{n}” in the Music app?"), a.clone()),
        Action::PlaylistAdd(ref n) => confirm(format!("Add the song that's playing to your “{n}” playlist in Music?"), a.clone()),
        Action::ClearDownloads => {
            let dir = dirs::home_dir().ok_or("No home folder.")?.join("Downloads");
            let items: Vec<PathBuf> = std::fs::read_dir(&dir).map_err(|e| e.to_string())?.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))).collect();
            if items.is_empty() {
                return done("Your Downloads folder is already empty.", "read_dir ~/Downloads");
            }
            // The Trash action previews the list and its size, and can be undone.
            super::storage::start(super::storage::Action::Trash(super::storage::Target::Paths(items)), ctx)
        }
        Action::PowerSchedule { what, hour, minute } => {
            let word = if what == Power::Shutdown { "shut down" } else { "start up (or wake)" };
            confirm(
                format!("Schedule your Mac to {word} at {}:{minute:02} {}? macOS asks for your password. {}This happens once; say “cancel scheduled shutdown” to remove it.", if hour % 12 == 0 { 12 } else { hour % 12 }, if hour < 12 { "AM" } else { "PM" }, if what == Power::Shutdown { "Unsaved work in open apps may stop it; apps get a chance to save. " } else { "Your Mac must be plugged in for a scheduled start-up. " }),
                a,
            )
        }
        Action::Stopwatch(Watch::Start) | Action::Stopwatch(Watch::Stop) | Action::Shuffle | Action::LikeSong | Action::NewDocument(_) | Action::DesktopIcons(_) => run(a, ctx),
        other => run(other, ctx),
    }
}

/// macOS's wake reasons in plain words.
fn plain_wake(why: &str) -> String {
    let w = why.to_lowercase();
    let plain = if w.contains("hid activity") || w.contains("useractivity") || w.contains("keyboard") { "you (keyboard, trackpad or mouse)" } else if w.contains("lid") { "opening the lid" } else if w.contains("pwrbutton") || w.contains("power button") { "the power button" } else if w.contains("usb") || w.contains("xhc") { "a USB device (keyboard, mouse…)" } else if w.contains("rtc") || w.contains("maintenance") || w.contains("scheduled") { "a scheduled task (maintenance, backup)" } else if w.contains("wifi") || w.contains("en0") || w.contains("arpt") || w.contains("network") { "the network (Wake for network access)" } else if w.contains("bluetooth") || w.contains("hid") || w.contains("keyboard") || w.contains("smc.") { "the keyboard, trackpad or Bluetooth" } else if w.contains("ac") && w.contains("attach") { "plugging in the charger" } else { "" };
    if plain.is_empty() { why.to_string() } else { plain.to_string() }
}

fn set_clipboard(text: &str) -> Result<(), String> {
    use std::io::Write;
    let mut child = std::process::Command::new("/usr/bin/pbcopy").stdin(std::process::Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    child.stdin.take().ok_or("No clipboard.")?.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    child.wait().map_err(|e| e.to_string())?;
    Ok(())
}

fn stopwatch_file() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("osbox").join("stopwatch.txt"))
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn elapsed_text(secs: i64) -> String {
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    match (h, m) {
        (0, 0) => format!("{s} seconds"),
        (0, _) => format!("{m} min {s} s"),
        _ => format!("{h} h {m} min"),
    }
}

const NOTES_LIST: &str = r#"tell application "Notes"
	set c to count of notes
	if c > 15 then set c to 15
	if c is 0 then return ""
	set ns to notes 1 thru c
	set out to ""
	repeat with n in ns
		set out to out & (name of n) & tab & (((current date) - (modification date of n)) as integer) & (character id 30)
	end repeat
	return out
end tell"#;

const NOTE_READ: &str = r#"on run argv
	set q to item 1 of argv
	tell application "Notes"
		if (count of notes) is 0 then return ""
		if q is "" then
			set n to note 1
		else
			set hits to (notes whose name contains q)
			if (count of hits) is 0 then return ""
			set n to item 1 of hits
		end if
		set t to plaintext of n
		if (length of t) > 3000 then set t to (text 1 thru 3000 of t) & "…"
		return (name of n) & (character id 30) & t
	end tell
end run"#;

const NOTE_APPEND: &str = r#"on run argv
	set q to item 1 of argv
	set addition to item 2 of argv
	tell application "Notes"
		set hits to (notes whose name contains q)
		if (count of hits) is 0 then return ""
		set n to item 1 of hits
		set body of n to (body of n) & "<div>" & addition & "</div>"
		return name of n
	end tell
end run"#;

fn ago(secs: i64) -> String {
    match secs {
        s if s < 3600 => format!("{} min ago", (s / 60).max(1)),
        s if s < 86400 => format!("{} h ago", s / 3600),
        s if s < 172800 => "yesterday".into(),
        s => format!("{} days ago", s / 86400),
    }
}

fn html_escape(t: &str) -> String {
    t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

pub fn run(a: Action, _ctx: &Context) -> Result<Outcome, String> {
    match a {
        Action::Guide(i) => {
            let (_, title, mine, place) = GUIDES.get(i).ok_or("Unknown guide.")?;
            let opened = open_place(place);
            // OSBox-authored guidance for the linked task, plus the action tip.
            let apple = GUIDE_APPLE.iter().find(|g| g.0 == *title).and_then(|g| super::macguide::by_name(g.1)).and_then(super::macguide::task);
            let steps = match apple {
                Some(t) => {
                    super::item("Read it on Apple's site", &t.topic, &format!("url:{}", t.url), None);
                    let body: String = t.steps.lines().take(12).collect::<Vec<_>>().join("\n");
                    let tip = mine.split_inclusive(['.', ':']).filter(|s| s.contains("say “") || s.contains("Say “")).map(str::trim).collect::<Vec<_>>().join(" ");
                    format!("{body}{}\n\nOSBox guidance. Apple reference: “{}”.", if tip.is_empty() { String::new() } else { format!("\n\nWith OSBox: {tip}") }, t.topic)
                }
                None => mine.to_string(),
            };
            let steps = steps.as_str();
            let where_ = match (opened, place.strip_prefix("app:")) {
                (true, Some(app)) => format!("I opened {app}.\n\n"),
                (true, None) => "I opened the right page of System Settings.\n\n".to_string(),
                (false, Some(app)) => format!("(In the {app} app.)\n\n"),
                (false, None) if !place.is_empty() => "(In System Settings.)\n\n".to_string(),
                _ => String::new(),
            };
            done(format!("{title}\n\n{where_}{steps}"), format!("Built-in guide; open {place}"))
        }
        Action::NotesList => {
            let out = apps::script("as", NOTES_LIST, &[], 60).map_err(|e| apps::advice(e, "Notes"))?;
            let notes: Vec<(String, i64)> = out.split('\u{1e}').filter_map(|r| r.split_once('\t')).map(|(n, a)| (n.to_string(), a.trim().parse().unwrap_or(0))).filter(|n| !n.0.trim().is_empty()).collect();
            if notes.is_empty() {
                return done("You have no notes yet. Say “make a note: …” to write one.", "Notes: count of notes");
            }
            let mut lines = vec![format!("Your {} most recent notes:", notes.len())];
            for (name, secs) in &notes {
                super::item(name, &ago(*secs), &format!("ask:read my {} note", name.chars().take(40).collect::<String>()), None);
                lines.push(format!("  {name}   {}", ago(*secs)));
            }
            lines.push("Say “read my … note” to see one, or “add … to my … note”.".into());
            done(lines.join("\n"), "Notes: name, modification date of notes")
        }
        Action::NoteRead(name) => {
            let q = name.clone().unwrap_or_default();
            let out = apps::script("as", NOTE_READ, &[&q], 60).map_err(|e| apps::advice(e, "Notes"))?;
            let Some((title, body)) = out.split_once('\u{1e}') else {
                return Err(match name {
                    Some(n) => format!("I couldn't find a note called “{n}”. Say “show my notes” to see their names."),
                    None => "You have no notes yet.".into(),
                });
            };
            let body = body.trim_start_matches(title).trim();
            done(format!("“{title}”\n\n{}", if body.is_empty() { "(empty)" } else { body }), "Notes: plaintext of note")
        }
        Action::NoteAppend { note, text } => {
            let out = apps::script("as", NOTE_APPEND, &[&note, &html_escape(&text)], 60).map_err(|e| apps::advice(e, "Notes"))?;
            if out.is_empty() {
                return Err(format!("I couldn't find a note called “{note}”. Say “show my notes” to see their names, or “make a note called {note}”."));
            }
            done(format!("Added “{text}” to “{out}” in Notes. (Undo it in Notes with ⌘Z, or edit the note.)"), "Notes: set body of note")
        }
        Action::Stopwatch(w) => {
            let file = stopwatch_file().ok_or("No Application Support folder.")?;
            let started = std::fs::read_to_string(&file).ok().and_then(|t| t.trim().parse::<i64>().ok());
            match (w, started) {
                (Watch::Start, Some(t)) => done(format!("A stopwatch is already running: {} so far. Say “stop the stopwatch” to stop it.", elapsed_text(now_secs() - t)), "stopwatch file"),
                (Watch::Start, None) => {
                    let _ = std::fs::create_dir_all(file.parent().unwrap_or(&file));
                    std::fs::write(&file, now_secs().to_string()).map_err(|e| e.to_string())?;
                    done("Stopwatch started. Say “how long has it been” to check, or “stop the stopwatch”. It keeps counting even if you quit OSBox.", "stopwatch file written")
                }
                (_, None) => done("No stopwatch is running. Say “start a stopwatch”.", "no stopwatch file"),
                (Watch::Show, Some(t)) => done(format!("{} so far.", elapsed_text(now_secs() - t)), "stopwatch file"),
                (Watch::Stop, Some(t)) => {
                    let _ = std::fs::remove_file(&file);
                    done(format!("Stopped at {}.", elapsed_text(now_secs() - t)), "stopwatch file removed")
                }
            }
        }
        Action::TimeFromNow(mins) => {
            let when = mac::cmd("/bin/date", &[&format!("-v+{mins}M"), "+%-I:%M %p on %A"])?;
            let span = if mins % 60 == 0 { format!("{} hour{}", mins / 60, if mins == 60 { "" } else { "s" }) } else if mins > 60 { format!("{} h {} min", mins / 60, mins % 60) } else { format!("{mins} minutes") };
            done(format!("In {span} it will be {}. Say “remind me in {span} to …” to get a reminder then.", when.trim()), "date -v")
        }
        Action::PhotosCount => {
            let out = apps::script("as", r#"tell application "Photos" to return ((count of media items) as text) & tab & ((count of albums) as text)"#, &[], 120).map_err(|e| apps::advice(e, "Photos"))?;
            let mut f = out.split('\t');
            let (items, albums) = (f.next().unwrap_or("0").trim().to_string(), f.next().unwrap_or("0").trim().to_string());
            done(format!("Your Photos library has {items} photos and videos in {albums} albums. Say “how big is my photos library” for the space it takes."), "Photos: count of media items")
        }
        Action::Shuffle => {
            let out = apps::script("as", r#"tell application "Music"
	set shuffle enabled to true
	try
		play library playlist 1
	end try
	delay 1
	if player state is playing then return (name of current track) & tab & (artist of current track)
	return ""
end tell"#, &[], 40).map_err(|e| apps::advice(e, "Music"))?;
            match out.split_once('\t') {
                Some((t, artist)) => done(format!("Shuffling your music: “{t}” by {artist}. Say “next song” to skip."), "Music: shuffle and play"),
                None => done("Shuffle is on, but your Music library has nothing to play yet. Pick a playlist or station in Music and it will shuffle.", "Music: shuffle on"),
            }
        }
        Action::LikeSong => {
            let out = apps::script("as", r#"tell application "Music"
	if player state is stopped then return ""
	set t to current track
	try
		set favorited of t to true
	on error
		set loved of t to true
	end try
	return name of t
end tell"#, &[], 30).map_err(|e| apps::advice(e, "Music"))?;
            if out.is_empty() {
                return done("Nothing is playing in Music right now.", "Music: player stopped");
            }
            done(format!("Added “{out}” to your favourites in Music."), "Music: favorited of current track")
        }
        Action::PlaylistNew(name) => {
            apps::script("as", r#"on run argv
	tell application "Music" to make new user playlist with properties {name:(item 1 of argv)}
end run"#, &[&name], 30).map_err(|e| apps::advice(e, "Music"))?;
            done(format!("Made the playlist “{name}” in Music. While a song plays, say “add this song to my {name} playlist”."), "Music: make new user playlist")
        }
        Action::PlaylistAdd(name) => {
            let out = apps::script("as", r#"on run argv
	tell application "Music"
		if player state is stopped then return "STOPPED"
		set hits to (every user playlist whose name is (item 1 of argv))
		if (count of hits) is 0 then set hits to (every user playlist whose name contains (item 1 of argv))
		if (count of hits) is 0 then return "NOLIST"
		duplicate current track to item 1 of hits
		return (name of current track) & tab & (name of item 1 of hits)
	end tell
end run"#, &[&name], 30).map_err(|e| apps::advice(e, "Music"))?;
            match out.as_str() {
                "STOPPED" => Err("Nothing is playing in Music right now.".into()),
                "NOLIST" => Err(format!("There's no playlist called “{name}”. Say “make a playlist called {name}” first.")),
                _ => {
                    let (song, list) = out.split_once('\t').unwrap_or((&out, &name));
                    done(format!("Added “{song}” to “{list}”."), "Music: duplicate current track to playlist")
                }
            }
        }
        Action::NewDocument(kind) => {
            let (app, alt, what) = match kind {
                Doc::Text => ("Pages", Some("TextEdit"), "document"),
                Doc::Spreadsheet => ("Numbers", None, "spreadsheet"),
                Doc::Presentation => ("Keynote", None, "presentation"),
            };
            let chosen = if mac::find_app(app).is_some() { app } else if let Some(a) = alt { a } else {
                return Err(format!("{app}, Apple's free {what} app, isn't installed. Get it from the App Store (say “open app store” and search for {app}). If you use Microsoft Office or Google, open that instead."));
            };
            if !mac::windows_allowed() {
                return done(format!("(Would open a new {what} in {chosen}.)"), "windows off");
            }
            apps::script("as", &format!("tell application \"{chosen}\"\n\tactivate\n\tmake new document\nend tell"), &[], 60).map_err(|e| apps::advice(e, chosen))?;
            done(format!("Opened a new blank {what} in {chosen}. Press ⌘S to save it and give it a name."), format!("{chosen}: make new document"))
        }
        Action::Spell(word) => {
            let js = format!(
                "ObjC.import('AppKit'); var sc=$.NSSpellChecker.sharedSpellChecker; var w={}; var r=sc.checkSpellingOfStringStartingAt($(w),0); if (r.length==0) {{'OK'}} else {{ var g=sc.guessesForWordRangeInStringLanguageInSpellDocumentWithTag($.NSMakeRange(0,w.length),$(w),$(),0); var a=[]; for (var i=0;i<g.count&&i<4;i++) a.push(ObjC.unwrap(g.objectAtIndex(i))); a.join(',') }}",
                serde_json::to_string(&word).unwrap_or_default()
            );
            let out = mac::jxa(&js)?;
            let spaced = |w: &str| w.chars().map(|c| c.to_string()).collect::<Vec<_>>().join("-");
            if out.trim() == "OK" {
                return done(format!("“{word}” is spelled right: {}.", spaced(&word.to_uppercase())), "NSSpellChecker");
            }
            let guesses: Vec<&str> = out.split(',').map(str::trim).filter(|g| !g.is_empty()).collect();
            match guesses.first() {
                Some(best) => done(format!("It's spelled “{best}”: {}.{}", spaced(&best.to_uppercase()), if guesses.len() > 1 { format!(" (Or maybe: {}.)", guesses[1..].join(", ")) } else { String::new() }), "NSSpellChecker guesses"),
                None => done(format!("I don't know “{word}”, and the Mac's dictionary has no suggestion for it."), "NSSpellChecker: no guesses"),
            }
        }
        Action::DesktopIcons(on) => mac::set_default("com.apple.finder", "CreateDesktop", "bool", if on { "true" } else { "false" }, Some("Finder"), false, if on { "Your desktop icons are back" } else { "Your desktop icons are hidden (the files are still in the Desktop folder). Say “show desktop icons” or “undo” to bring them back" }),
        Action::AllWindows => {
            if mac::windows_allowed() {
                mac::cmd("/usr/bin/open", &["-a", "Mission Control"])?;
            }
            done("Showing all your windows (Mission Control). Click one to go to it, or press Esc. Next time: swipe up with three fingers, or press F3.", "open -a Mission Control")
        }
        Action::NewFinderWindow => {
            if mac::windows_allowed() {
                apps::script("as", "tell application \"Finder\"\n\tmake new Finder window\n\tactivate\nend tell", &[], 20).map_err(|e| apps::advice(e, "Finder"))?;
            }
            done("Opened a new Finder window. (⌘N does the same whenever Finder is in front.)", "Finder: make new Finder window")
        }
        Action::Apple(i, others) => super::macguide::show(i, &others),
        Action::AppleChoices(list) => super::macguide::choices(&list),
        Action::TrashWarning(on) => mac::set_default("com.apple.finder", "WarnOnEmptyTrash", "bool", if on { "true" } else { "false" }, Some("Finder"), false, if on { "Finder will ask before emptying the Trash again" } else { "Finder no longer asks “Are you sure?” before emptying the Trash (say “undo” to bring the question back)" }),
        Action::TrashAutoEmpty(on) => mac::set_default("com.apple.finder", "FXRemoveOldTrashItems", "bool", if on { "true" } else { "false" }, Some("Finder"), false, if on { "Items in the Trash are now deleted for good after 30 days" } else { "The Trash no longer empties itself after 30 days" }),
        Action::WakeReasons => {
            // The full log is huge: only its recent wake lines.
            let log = mac::cmd("/bin/sh", &["-c", "/usr/bin/pmset -g log | /usr/bin/grep -E ' Wake  .*due to' | /usr/bin/tail -300"]).unwrap_or_default();
            let wakes: Vec<&str> = log.lines().filter(|l| l.contains("due to")).collect();
            if wakes.is_empty() {
                return done("I found no recent wake-ups in the power log.", "pmset -g log");
            }
            let mut counts: Vec<(String, usize)> = vec![];
            for l in &wakes {
                let why = l.split("due to").nth(1).unwrap_or("").split(" Using").next().unwrap_or("").trim().to_string();
                let why = plain_wake(&why);
                match counts.iter_mut().find(|c| c.0 == why) {
                    Some(c) => c.1 += 1,
                    None => counts.push((why, 1)),
                }
            }
            counts.sort_by(|a, b| b.1.cmp(&a.1));
            let last = wakes.last().map(|l| l.split_whitespace().take(2).collect::<Vec<_>>().join(" ")).unwrap_or_default();
            let days = wakes.first().and_then(|l| l.split_whitespace().next()).unwrap_or("").to_string();
            let mut lines = vec![format!("Your Mac woke {} times since {days} (last: {last}). Most common reasons:", wakes.len())];
            lines.extend(counts.iter().take(5).map(|(w, n)| format!("  {w} — {n}×")));
            lines.push("Waking for the lid, keyboard or power button is normal. Frequent network wake-ups come from “Wake for network access” (System Settings › Battery › Options).".into());
            done(lines.join("\n"), "pmset -g log: Wake … due to")
        }
        Action::SleepBlockers => {
            let out = mac::cmd("/usr/bin/pmset", &["-g", "assertions"]).unwrap_or_default();
            let mut apps: Vec<String> = vec![];
            for l in out.lines().filter(|l| l.contains("pid ") && (l.contains("PreventUserIdleSystemSleep") || l.contains("PreventSystemSleep") || l.contains("PreventUserIdleDisplaySleep"))) {
                let who = l.split('(').nth(1).and_then(|x| x.split(')').next()).unwrap_or("").to_string();
                let why = l.split("named:").nth(1).map(|x| x.trim().trim_matches('"').to_string()).unwrap_or_default();
                let item = if why.is_empty() { who.clone() } else { format!("{who} ({why})") };
                if !who.is_empty() && !apps.contains(&item) && who != "powerd" {
                    apps.push(item);
                }
            }
            if apps.is_empty() {
                return done("Nothing is keeping your Mac awake right now: it should sleep on its normal schedule. Check the timing in System Settings › Lock Screen.", "pmset -g assertions");
            }
            done(format!("These are keeping your Mac awake right now:\n{}\nPlaying video or music, downloads and screen sharing do this on purpose. Quit the app (or pause it) and your Mac sleeps as usual.", apps.iter().take(8).map(|a| format!("  • {a}")).collect::<Vec<_>>().join("\n")), "pmset -g assertions")
        }
        Action::Ports => {
            let out = mac::cmd("/usr/sbin/system_profiler", &["SPUSBHostDataType", "SPThunderboltDataType", "-detailLevel", "mini"]).unwrap_or_default();
            let mut devices: Vec<String> = vec![];
            for l in out.lines() {
                let t = l.trim();
                let indent = l.len() - l.trim_start().len();
                if t.ends_with(':') && indent >= 8 && !t.contains("Bus") && !t.starts_with("USB ") && !t.contains("Thunderbolt") && !t.contains("Port") {
                    let name = t.trim_end_matches(':').to_string();
                    if !devices.contains(&name) {
                        devices.push(name);
                    }
                }
            }
            let model = mac::cmd("/usr/sbin/sysctl", &["-n", "hw.model"]).unwrap_or_default();
            let mut text = if devices.is_empty() { "Nothing is plugged into the USB or Thunderbolt ports right now.".to_string() } else { format!("Plugged in now:\n{}", devices.iter().map(|d| format!("  • {d}")).collect::<Vec<_>>().join("\n")) };
            text.push_str(&format!("\n\nTo see which ports your Mac ({}) has and what each is for, say “what Mac do I have”, or read Apple's page about your model's ports.", model.trim()));
            done(text, "system_profiler SPUSBHostDataType SPThunderboltDataType")
        }
        Action::FinderView(view) => {
            if !mac::windows_allowed() {
                return done(format!("(Would show the front Finder window as {view} view.)"), "windows off");
            }
            apps::script("as", &format!("tell application \"Finder\"\n\tif (count of Finder windows) is 0 then make new Finder window\n\tset current view of front Finder window to {view} view\n\tactivate\nend tell"), &[], 20).map_err(|e| apps::advice(e, "Finder"))?;
            done(format!("The front Finder window now shows {view} view. (⌘1–⌘4 switch views: icons, list, columns, gallery.)"), "Finder: set current view")
        }
        Action::FoldersFirst(on) => mac::set_default("com.apple.finder", "_FXSortFoldersFirst", "bool", if on { "true" } else { "false" }, Some("Finder"), false, if on { "Finder now keeps folders on top when sorting by name" } else { "Finder now sorts folders together with files" }),
        Action::BackupExclude { path, exclude } => {
            let target = match path {
                Some(p) => PathBuf::from(p.replacen('~', &dirs::home_dir().unwrap_or_default().to_string_lossy(), 1)),
                None => mac::finder_selection().ok().and_then(|v| v.into_iter().next()).ok_or("Select the file or folder in Finder first (or type its path), then ask again.")?,
            };
            mac::cmd("/usr/bin/tmutil", &[if exclude { "addexclusion" } else { "removeexclusion" }, &target.to_string_lossy()])?;
            super::journal::record("setting", &format!("Time Machine {} {}", if exclude { "skips" } else { "includes" }, target.display()), serde_json::json!({"kind": "steps", "steps": [["/usr/bin/tmutil", if exclude { "removeexclusion" } else { "addexclusion" }, target.to_string_lossy()]]}))?;
            done(format!("Time Machine will {} {} in future backups. (Say “undo” to change it back.)", if exclude { "leave out" } else { "include" }, super::files::pretty(&target)), if exclude { "tmutil addexclusion" } else { "tmutil removeexclusion" })
        }
        Action::ShareWithUsers => {
            let item = mac::finder_selection().ok().and_then(|v| v.into_iter().next()).ok_or("Select the file in Finder first, then ask again.")?;
            super::storage::start(super::storage::Action::Copy { what: super::storage::Target::Paths(vec![item]), to: super::storage::Dest::Place(super::Place::Path(PathBuf::from("/Users/Shared"))) }, _ctx)
        }
        Action::WhereAmI => {
            let (dir, from) = match (&_ctx.cwd, mac::finder_folder()) {
                (Some(d), _) => (d.clone(), "You're in"),
                (None, Some(d)) => (d, "The front Finder window shows"),
                (None, None) => (dirs::home_dir().unwrap_or_default(), "No Finder window is open; your home folder is"),
            };
            let items = std::fs::read_dir(&dir).map(|r| r.filter_map(|e| e.ok()).filter(|e| !e.file_name().to_string_lossy().starts_with('.')).count()).unwrap_or(0);
            super::item("Show it in Finder", &dir.to_string_lossy(), &format!("reveal:{}", dir.display()), None);
            let project = super::project::name_of(&dir).map(|p| format!("\nIt's part of the coding project “{p}”: say “what is this project” for more.")).unwrap_or_default();
            done(format!("{from} {} ({items} items).\nFull path: {}{project}", super::files::pretty(&dir), dir.display()), "current folder")
        }
        Action::OpenSiri => {
            if mac::windows_allowed() {
                mac::cmd("/usr/bin/open", &["-a", "Siri"])?;
            }
            done("Siri is listening: ask your question. (Turn Siri on first in System Settings › Siri if nothing happens.)", "open -a Siri")
        }
        Action::ClipboardOneLine => {
            let text = mac::cmd("/usr/bin/pbpaste", &[])?;
            if text.trim().is_empty() {
                return done("Your clipboard has no text. Copy some first (⌘C).", "pbpaste: empty");
            }
            let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
            set_clipboard(&joined)?;
            done(format!("Your clipboard is now one line ({} characters). Paste it with ⌘V.", joined.chars().count()), "pbpaste | join | pbcopy")
        }
        Action::CopyDate => {
            let date = mac::cmd("/bin/date", &["+%B %-d, %Y"])?.trim().to_string();
            set_clipboard(&date)?;
            done(format!("Copied “{date}”. Click where it should go and press ⌘V."), "date | pbcopy")
        }
        Action::OpenClipboardLink => {
            let text = mac::cmd("/usr/bin/pbpaste", &[])?;
            let link = text.split_whitespace().find(|w| w.starts_with("http://") || w.starts_with("https://")).map(|w| w.trim_end_matches(['.', ',', ')', '"', '\''])).map(str::to_string);
            let Some(link) = link.or_else(|| text.split_whitespace().find(|w| w.starts_with("www.")).map(|w| format!("https://{w}"))) else {
                return done("There's no web link on your clipboard. Copy one first (right-click a link › Copy Link).", "pbpaste: no link");
            };
            if mac::windows_allowed() {
                mac::cmd("/usr/bin/open", &[&link])?;
            }
            done(format!("Opened {link} in your browser."), "open URL from clipboard")
        }
        Action::ClearDownloads => Err("Say “clear my downloads” again to see what would be moved to the Trash.".into()),
        Action::PowerSchedule { what, hour, minute } => {
            let when = mac::cmd("/bin/date", &["+%m/%d/%Y"])?;
            let now = mac::cmd("/bin/date", &["+%H%M"])?.trim().parse::<u32>().unwrap_or(0);
            // Later today, or tomorrow if that time has passed.
            let day = if hour * 100 + minute > now { when.trim().to_string() } else { mac::cmd("/bin/date", &["-v+1d", "+%m/%d/%Y"])?.trim().to_string() };
            let kind = if what == Power::Shutdown { "shutdown" } else { "wakeorpoweron" };
            mac::admin(&format!("/usr/bin/pmset schedule {kind} \"{day} {hour:02}:{minute:02}:00\""), "OSBox wants to schedule your Mac's power.")?;
            done(format!("Done: your Mac will {} on {day} at {hour:02}:{minute:02}. To see or cancel it, say “show scheduled power events”.", if what == Power::Shutdown { "shut down" } else { "start up" }), format!("pmset schedule {kind}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rt(s: &str) -> Option<Act> {
        route(&super::super::router::normalize(s))
    }

    #[test]
    fn routes_everyday_activities() {
        assert_eq!(rt("show my notes"), Some(Act::Everyday(Action::NotesList)));
        assert_eq!(rt("read my last note"), Some(Act::Everyday(Action::NoteRead(None))));
        assert_eq!(rt("add milk to my groceries note"), Some(Act::Everyday(Action::NoteAppend { note: "groceries".into(), text: "milk".into() })));
        assert_eq!(rt("jot new Password hint in my Ideas note"), Some(Act::Everyday(Action::NoteAppend { note: "Ideas".into(), text: "new Password hint".into() })));
        assert_eq!(rt("start a stopwatch"), Some(Act::Everyday(Action::Stopwatch(Watch::Start))));
        assert_eq!(rt("stop the stopwatch"), Some(Act::Everyday(Action::Stopwatch(Watch::Stop))));
        assert_eq!(rt("what's 3 hours from now"), Some(Act::Everyday(Action::TimeFromNow(180))));
        assert_eq!(rt("spell necessary"), Some(Act::Everyday(Action::Spell("necessary".into()))));
        assert_eq!(rt("shut down at 11pm"), Some(Act::Everyday(Action::PowerSchedule { what: Power::Shutdown, hour: 23, minute: 0 })));
        assert_eq!(rt("schedule startup at 7am"), Some(Act::Everyday(Action::PowerSchedule { what: Power::Startup, hour: 7, minute: 0 })));
        assert_eq!(rt("make a playlist called road trip"), Some(Act::Everyday(Action::PlaylistNew("road trip".into()))));
        assert_eq!(rt("hide desktop icons"), Some(Act::Everyday(Action::DesktopIcons(false))));
        assert!(matches!(rt("turn off siri"), Some(Act::Everyday(Action::Guide(_)))));
        assert!(matches!(rt("remove music from the dock"), Some(Act::Everyday(Action::Guide(_)))));
        assert_eq!(rt("open music"), Some(Act::OpenApp("music".into())));
    }

    /// The Apple task each hand-written guide stands for (when one clearly matches).
    pub fn apple_for(i: usize) -> Option<(usize, f32)> {
        let (keys, title, _, _) = GUIDES.get(i)?;
        super::super::macguide::search(&format!("{} {}", title, keys.first().unwrap_or(&"")), 1).first().copied()
    }

    #[test]
    #[ignore]
    fn print_guide_mapping() {
        for i in 0..GUIDES.len() {
            let m = apple_for(i).map(|(t, s)| format!("{s:.2} {} | {}", super::super::macguide::task(t).map(|x| x.task.as_str()).unwrap_or(""), super::super::macguide::task(t).map(|x| x.topic.as_str()).unwrap_or(""))).unwrap_or_default();
            eprintln!("MAP {i:3} {:38} {m}", GUIDES[i].1);
        }
    }

    #[test]
    fn apple_links_exist() {
        for (title, task) in GUIDE_APPLE {
            assert!(GUIDES.iter().any(|g| g.1 == *title), "{title}");
            assert!(super::super::macguide::by_name(task).is_some(), "{task}");
        }
    }

    #[test]
    fn guides_have_steps() {
        for g in GUIDES {
            assert!(!g.0.is_empty() && g.2.len() > 40, "{}", g.1);
        }
    }
}
