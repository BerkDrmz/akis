import SwiftUI

struct ScheduleDateField: View {
    @Binding var date: Date

    static func suggestedDate(after now: Date = .now) -> Date {
        let future = now.addingTimeInterval(15 * 60)
        return Calendar.current.dateInterval(of: .minute, for: future)?.start ?? future
    }

    var body: some View {
        DatePicker("Başlangıç", selection: $date, displayedComponents: [.date, .hourAndMinute])
    }
}

struct ScheduleEditor: View {
    let filename: String
    let save: (Date) throws -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var date: Date
    @State private var error: String?

    init(filename: String, date: Date?, save: @escaping (Date) throws -> Void) {
        self.filename = filename
        self.save = save
        _date = State(initialValue: date ?? ScheduleDateField.suggestedDate())
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("İndirmeyi zamanla").font(.title2.weight(.semibold))
                .accessibilityAddTraits(.isHeader)
            Text(filename).lineLimit(1).truncationMode(.middle)
                .foregroundStyle(.secondary)
            ScheduleDateField(date: $date)
            if let error {
                Label(error, systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.secondary)
            }
            Divider()
            HStack {
                Spacer()
                Button("Vazgeç") { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Planla") {
                    do {
                        try save(date)
                        dismiss()
                    } catch {
                        self.error = error.localizedDescription
                    }
                }
                .keyboardShortcut(.defaultAction)
            }
        }
        .padding(24)
        .frame(width: 400)
    }
}
