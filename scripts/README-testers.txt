Companions - experimental Windows 11 x64 tester builds

Extract this package into a folder you control. Supply your own delegated
Microsoft Graph access token in a plain UTF-8 file named graph.token beside
the three executables, then double-click calendar.exe, files.exe or people.exe.
The apps always use that sibling file, not the current working directory.
Keep the file private: it is a plaintext credential. Never share, commit or
include it in bug reports. Delete it when finished testing.

These opt-in builds cannot sign in, acquire tokens or refresh them. Missing,
malformed or expired tokens show setup instructions instead of sample data.
Replace the token and reopen the app when it expires. Graph validates the
token and its permissions; a locally decoded token is not proof of identity.
Production authentication and a shipping app registration remain future work.

Required delegated work/school account permissions:
Calendar: User.Read, Calendars.Read
Files: User.Read, Files.Read.All, Sites.Read.All, People.Read
People: User.Read, People.Read, ProfilePhoto.Read.All, Calendars.ReadBasic
People reads presence from Teams when Teams runs and is signed in to the same
account.
Tenant policies and consent requirements still apply.

These unsigned experimental executables may trigger Windows SmartScreen.
Only run a package from a source and commit you trust. No installer, background
service, automatic updater or token generator is included.

The apps store account-bound, DPAPI-encrypted caches under
%LOCALAPPDATA%\OpenCompanion. To remove the example, close its apps, delete
graph.token and this folder, and delete that cache folder if no longer needed.

Source, build instructions and request flow:
https://github.com/pnp/companions
