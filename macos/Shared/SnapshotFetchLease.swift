import Darwin
import Foundation

/// This inode is separate from the snapshot lock and must never be unlinked.
final class SnapshotFetchLease {
  private let descriptor: Int32

  init(url: URL) throws {
    let opened = Darwin.open(
      url.path, O_RDWR | O_CREAT | O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK, 0o600)
    guard opened >= 0 else { throw SnapshotError.coordination(errno) }
    var status = stat()
    guard fstat(opened, &status) == 0 else {
      let code = errno
      Darwin.close(opened)
      throw SnapshotError.coordination(code)
    }
    guard status.st_mode & S_IFMT == S_IFREG else {
      Darwin.close(opened)
      throw SnapshotError.coordination(EINVAL)
    }
    descriptor = opened
  }

  func tryAcquire() throws -> Bool {
    while flock(descriptor, LOCK_EX | LOCK_NB) != 0 {
      let code = errno
      if code == EINTR { continue }
      if code == EWOULDBLOCK { return false }
      throw SnapshotError.coordination(code)
    }
    return true
  }

  func recordCompletion(_ revision: UUID?) throws {
    let bytes = Array((revision?.uuidString ?? "").utf8)
    guard ftruncate(descriptor, 0) == 0 else { throw SnapshotError.coordination(errno) }
    if !bytes.isEmpty {
      let written = bytes.withUnsafeBytes { pwrite(descriptor, $0.baseAddress, $0.count, 0) }
      guard written == bytes.count else { throw SnapshotError.coordination(EIO) }
    }
  }

  func completedRevision() throws -> UUID? {
    var bytes = [UInt8](repeating: 0, count: 37)
    let count = bytes.withUnsafeMutableBytes { pread(descriptor, $0.baseAddress, $0.count, 0) }
    guard count >= 0 else { throw SnapshotError.coordination(errno) }
    guard count == 36 else { return nil }
    return UUID(uuidString: String(decoding: bytes.prefix(count), as: UTF8.self))
  }

  deinit {
    _ = flock(descriptor, LOCK_UN)
    Darwin.close(descriptor)
  }
}
