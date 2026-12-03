// osbox-pim: calendar, reminders and contacts for OSBox.
//
// Built once into the shared runtime and packaged with either frontend.
// Usage descriptions are embedded for standalone CLI use. macOS attributes
// permission to the responsible process; do not assume CLI/app grants are shared.
// Only explicit request-* commands ask for access.
//
// Same commands and output as OSBox's earlier scripts:
//   events FROM TO                 lines: start  end  allDay  title  calendar  location
//   add-event TITLE START END ALLDAY   OK  id  calendar | NOCAL | ERR text
//   remove-event ID                OK | GONE | ERR text
//   reminders                      lines: due  title  list
//   add-reminder TITLE [DUE] [URL] [NOTES]   OK  id  list | NOCAL | ERR text
//   remove-reminder ID             OK | GONE | ERR text
//   access-events | access-reminders   OK | DENIED
//   request-events | request-reminders | request-contacts   asks macOS, waits: OK | DENIED
//   contact NAME                   lines: N name / P label number / E label address
//   add-contact NAME PHONE EMAIL   OK  id | ERR text
//   remove-contact ID              OK | GONE | ERR text
//   events2 FROM TO                lines: id start end allDay title calendar location url notes attendees
//   move-event ID NEWSTART         OK  oldStart | GONE | ERR text   (keeps the length)
//   complete-reminder TEXT         OK  id  title | NONE | MANY  title1|title2…
//   uncomplete-reminder ID         OK | GONE | ERR text
// Times are seconds since 1970. Prints DENIED when access isn't allowed.
import Contacts
import EventKit
import Foundation

func clean(_ s: String?) -> String {
    (s ?? "").replacingOccurrences(of: "[\t\n\r]+", with: " ", options: .regularExpression)
}

func date(_ s: String) -> Date { Date(timeIntervalSince1970: Double(s) ?? 0) }

func fullAccess(_ type: EKEntityType, write: Bool) -> Bool {
    let status = EKEventStore.authorizationStatus(for: type)
    return status == .fullAccess || (write && status == .writeOnly)
}

let args = Array(CommandLine.arguments.dropFirst())
guard let mode = args.first else {
    print("ERR mode")
    exit(0)
}
let arg = { (i: Int) -> String in i < args.count ? args[i] : "" }

// From the command line (o): explicitly request access and wait for the answer.
// The permission prompt identifies the responsible app for this launch context.
if mode.hasPrefix("request-") {
    let done = DispatchSemaphore(value: 0)
    var granted = false
    let finish: (Bool, Error?) -> Void = { ok, _ in granted = ok; done.signal() }
    switch mode {
    case "request-events": EKEventStore().requestFullAccessToEvents(completion: finish)
    case "request-reminders": EKEventStore().requestFullAccessToReminders(completion: finish)
    case "request-contacts": CNContactStore().requestAccess(for: .contacts, completionHandler: finish)
    default: print("ERR mode"); exit(0)
    }
    _ = done.wait(timeout: .now() + 120)
    print(granted ? "OK" : "DENIED")
    exit(0)
}

if mode == "contact" {
    let status = CNContactStore.authorizationStatus(for: .contacts)
    guard status == .authorized || status.rawValue == 4 else { print("DENIED"); exit(0) }
    let store = CNContactStore()
    let keys = [CNContactGivenNameKey, CNContactFamilyNameKey, CNContactOrganizationNameKey, CNContactPhoneNumbersKey, CNContactEmailAddressesKey] as [CNKeyDescriptor]
    let found = (try? store.unifiedContacts(matching: CNContact.predicateForContacts(matchingName: arg(1)), keysToFetch: keys)) ?? []
    var out: [String] = []
    for contact in found.prefix(8) {
        var name = "\(contact.givenName) \(contact.familyName)".trimmingCharacters(in: .whitespaces)
        if name.isEmpty { name = contact.organizationName }
        out.append("N\t\(clean(name))")
        for phone in contact.phoneNumbers {
            out.append("P\t\(clean(phone.label.map { CNLabeledValue<NSString>.localizedString(forLabel: $0) }))\t\(clean(phone.value.stringValue))")
        }
        for mail in contact.emailAddresses {
            out.append("E\t\(clean(mail.label.map { CNLabeledValue<NSString>.localizedString(forLabel: $0) }))\t\(clean(mail.value as String))")
        }
    }
    print(out.joined(separator: "\n"))
    exit(0)
}

if mode == "add-contact" || mode == "remove-contact" {
    let status = CNContactStore.authorizationStatus(for: .contacts)
    guard status == .authorized || status.rawValue == 4 else { print("DENIED"); exit(0) }
    let store = CNContactStore()
    let request = CNSaveRequest()
    if mode == "add-contact" {
        let contact = CNMutableContact()
        let parts = arg(1).split(separator: " ", maxSplits: 1).map(String.init)
        contact.givenName = parts.first ?? ""
        contact.familyName = parts.count > 1 ? parts[1] : ""
        if !arg(2).isEmpty { contact.phoneNumbers = [CNLabeledValue(label: CNLabelPhoneNumberMobile, value: CNPhoneNumber(stringValue: arg(2)))] }
        if !arg(3).isEmpty { contact.emailAddresses = [CNLabeledValue(label: CNLabelHome, value: arg(3) as NSString)] }
        request.add(contact, toContainerWithIdentifier: nil)
        do { try store.execute(request); print("OK\t\(contact.identifier)") } catch { print("ERR \(error.localizedDescription)") }
    } else {
        guard let found = try? store.unifiedContact(withIdentifier: arg(1), keysToFetch: [CNContactIdentifierKey as CNKeyDescriptor]) else { print("GONE"); exit(0) }
        request.delete(found.mutableCopy() as! CNMutableContact)
        do { try store.execute(request); print("OK") } catch { print("ERR \(error.localizedDescription)") }
    }
    exit(0)
}

let type: EKEntityType = mode.contains("reminder") ? .reminder : .event
if mode.hasPrefix("access") {
    print(fullAccess(type, write: false) ? "OK" : "DENIED")
    exit(0)
}
guard fullAccess(type, write: mode.hasPrefix("add") || mode.hasPrefix("remove")) else {
    print("DENIED")
    exit(0)
}
let store = EKEventStore()

switch mode {
case "events":
    let events = store.events(matching: store.predicateForEvents(withStart: date(arg(1)), end: date(arg(2)), calendars: nil))
    print(events.map { e in
        [String(e.startDate.timeIntervalSince1970), String(e.endDate.timeIntervalSince1970), e.isAllDay ? "1" : "0", clean(e.title), clean(e.calendar?.title), clean(e.location)].joined(separator: "\t")
    }.joined(separator: "\n"))
case "events2":
    // Everything OSBox needs to find, join, move or cancel a meeting.
    let events = store.events(matching: store.predicateForEvents(withStart: date(arg(1)), end: date(arg(2)), calendars: nil))
    print(events.map { e in
        let people = (e.attendees ?? []).compactMap { $0.name ?? $0.url.absoluteString.replacingOccurrences(of: "mailto:", with: "") }.joined(separator: ", ")
        return [clean(e.eventIdentifier), String(e.startDate.timeIntervalSince1970), String(e.endDate.timeIntervalSince1970), e.isAllDay ? "1" : "0", clean(e.title), clean(e.calendar?.title), clean(e.location), clean(e.url?.absoluteString), String(clean(e.notes).prefix(600)), clean(people)].joined(separator: "\t")
    }.joined(separator: "\n"))
case "move-event":
    guard let event = store.event(withIdentifier: arg(1)) else { print("GONE"); break }
    let old = event.startDate!
    let length = event.endDate.timeIntervalSince(old)
    event.startDate = date(arg(2))
    event.endDate = event.startDate.addingTimeInterval(length)
    do { try store.save(event, span: .thisEvent, commit: true); print("OK\t\(old.timeIntervalSince1970)") } catch { print("ERR \(error.localizedDescription)") }
case "complete-reminder", "uncomplete-reminder":
    let done = DispatchSemaphore(value: 0)
    var items: [EKReminder] = []
    let predicate = mode == "complete-reminder" ? store.predicateForIncompleteReminders(withDueDateStarting: nil, ending: nil, calendars: nil) : store.predicateForReminders(in: nil)
    store.fetchReminders(matching: predicate) { found in items = found ?? []; done.signal() }
    _ = done.wait(timeout: .now() + 30)
    if mode == "uncomplete-reminder" {
        guard let item = items.first(where: { $0.calendarItemIdentifier == arg(1) }) else { print("GONE"); break }
        item.isCompleted = false
        do { try store.save(item, commit: true); print("OK") } catch { print("ERR \(error.localizedDescription)") }
        break
    }
    let wanted = arg(1).lowercased()
    let exact = items.filter { ($0.title ?? "").lowercased() == wanted }
    let matches = exact.isEmpty ? items.filter { ($0.title ?? "").lowercased().contains(wanted) } : exact
    if matches.isEmpty { print("NONE"); break }
    if matches.count > 1 { print("MANY\t" + matches.prefix(6).map { clean($0.title) }.joined(separator: "|")); break }
    let item = matches[0]
    item.isCompleted = true
    do { try store.save(item, commit: true); print("OK\t\(item.calendarItemIdentifier)\t\(clean(item.title))") } catch { print("ERR \(error.localizedDescription)") }
case "add-event":
    guard let calendar = store.defaultCalendarForNewEvents else { print("NOCAL"); break }
    let event = EKEvent(eventStore: store)
    event.title = arg(1)
    event.startDate = date(arg(2))
    event.endDate = date(arg(3))
    event.isAllDay = arg(4) == "1"
    event.calendar = calendar
    do {
        try store.save(event, span: .thisEvent, commit: true)
        // The 4th field is the id the Calendar app uses (to add invitees there).
        print("OK\t\(clean(event.eventIdentifier))\t\(clean(calendar.title))\t\(clean(event.calendarItemExternalIdentifier))")
    } catch {
        print("ERR \(error.localizedDescription)")
    }
case "remove-event":
    guard let event = store.event(withIdentifier: arg(1)) else { print("GONE"); break }
    do { try store.remove(event, span: .thisEvent, commit: true); print("OK") } catch { print("ERR \(error.localizedDescription)") }
case "reminders":
    let done = DispatchSemaphore(value: 0)
    var lines: [String] = []
    store.fetchReminders(matching: store.predicateForIncompleteReminders(withDueDateStarting: nil, ending: nil, calendars: nil)) { items in
        for r in items ?? [] {
            let due = r.dueDateComponents.flatMap { Calendar.current.date(from: $0) }.map { String($0.timeIntervalSince1970) } ?? ""
            lines.append([due, clean(r.title), clean(r.calendar?.title)].joined(separator: "\t"))
        }
        done.signal()
    }
    if done.wait(timeout: .now() + 30) == .timedOut { print("TIMEOUT") } else { print(lines.joined(separator: "\n")) }
case "add-reminder":
    guard let list = store.defaultCalendarForNewReminders() else { print("NOCAL"); break }
    let reminder = EKReminder(eventStore: store)
    reminder.title = arg(1)
    reminder.calendar = list
    if !arg(2).isEmpty {
        let due = date(arg(2))
        reminder.dueDateComponents = Calendar.current.dateComponents([.year, .month, .day, .hour, .minute], from: due)
        reminder.addAlarm(EKAlarm(absoluteDate: due))
    }
    // Optional link (an email's message:// address) and note.
    if !arg(3).isEmpty, let url = URL(string: arg(3)) { reminder.url = url }
    if !arg(4).isEmpty { reminder.notes = arg(4) }
    do {
        try store.save(reminder, commit: true)
        print("OK\t\(clean(reminder.calendarItemIdentifier))\t\(clean(list.title))")
    } catch {
        print("ERR \(error.localizedDescription)")
    }
case "remove-reminder":
    guard let item = store.calendarItem(withIdentifier: arg(1)) as? EKReminder else { print("GONE"); break }
    do { try store.remove(item, commit: true); print("OK") } catch { print("ERR \(error.localizedDescription)") }
default:
    print("ERR mode")
}
