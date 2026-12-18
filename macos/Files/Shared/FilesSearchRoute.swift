import Foundation

enum FilesSearchRoute: String, Sendable {
  case files, workIQ
  static func suggested(for query: String, enabled: Bool) -> Self {
    let text = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
    guard enabled, !text.isEmpty else { return .files }
    let words = text.split(whereSeparator: \.isWhitespace).map(String.init)
    guard words.count >= 3, let first = words.first else { return .files }
    let filename = text.trimmingCharacters(in: CharacterSet(charactersIn: "\"'?!"))
    let extensions: Set<String> = [
      "doc", "docx", "docm", "xls", "xlsx", "xlsm", "ppt", "pptx", "pdf",
      "md", "json", "txt", "csv", "xml", "html", "zip",
    ]
    if extensions.contains((filename as NSString).pathExtension) { return .files }
    let questions: Set<String> = [
      "what", "whats", "what's", "which", "where", "were", "who", "when", "why", "how",
      "is", "are", "was", "can", "could", "would", "should", "did", "does",
      "hva", "hvilket", "hvilken", "hvilke", "hvor", "hvem", "når", "hvordan",
    ]
    if questions.contains(first) { return .workIQ }
    let commands: Set<String> = ["find", "show", "locate", "finn", "vis"]
    let context: Set<String> = [
      "tagged", "mentioned", "discussed", "shared", "sent", "meeting",
      "yesterday", "last", "tagget", "nevnte", "delte", "sendte", "møte", "forrige",
    ]
    if commands.contains(first), words.count >= 5,
      words.contains(where: { context.contains($0.trimmingCharacters(in: .punctuationCharacters)) })
    {
      return .workIQ
    }
    return .files
  }
}
