import Foundation

@main
enum FilesStorageReader {
  static func main() {
    do {
      var store = try FilesStore.configured()
      _ = try FilesCacheDiagnostics.run(group: store.group, keychainGroup: store.keychainGroup)
      store.namespace = "storage-probe"
      guard let snapshot = try store.read(),
        snapshot.accountKey == FilesSnapshot.preview.accountKey,
        snapshot.files == FilesSnapshot.preview.files
      else { throw SnapshotError.invalidData }
      print("{\"sandboxed_files_cache\":\"passed\"}")
    } catch {
      print("{\"sandboxed_files_cache\":\"failed\"}")
      exit(2)
    }
  }
}
