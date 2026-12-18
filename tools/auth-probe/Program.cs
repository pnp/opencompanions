using System.Diagnostics;
using System.Buffers.Binary;
using System.Net;
using System.Net.Http.Headers;
using System.Security.Cryptography;
using System.Security.Claims;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;
using Microsoft.Identity.Client;
using Microsoft.Identity.Client.Broker;

internal static class Program
{
    private sealed record Scenario(string Name, string[] Scopes, Call[] Calls);
    private sealed record Call(string Name, string Path, string? Body = null);
    private sealed record Options(string Scenario, bool ExistingGrant, bool StaticGrant, bool Launch, bool Interactive, bool AppValidation, bool TokenOnly, bool Desktop = false);
    private const string DefaultClientId = "7acd1687-fdfb-43f1-814d-f3e8bb8d604a";
    [DllImport("user32.dll", SetLastError = true)]
    private static extern bool AllowSetForegroundWindow(uint processId);
    private sealed class BrokerParent(bool interactive) : Form
    {
        protected override bool ShowWithoutActivation => !interactive;
    }

    private static readonly string[] Names = ["baseline", "calendar", "files", "people"];

    [STAThread]
    private static int Main(string[] args)
    {
        if (args.SequenceEqual(["--self-test"]))
            return SelfTest();
        if (args.SequenceEqual(["--handoff-self-test"]))
            return Environment.GetEnvironmentVariable("OPENCOMPANION_DEV_TOKEN") == "synthetic.demo.token" ? 0 : 1;
        if (args.SequenceEqual(["--refresh-pipe-self-test"]))
        {
            using var input = Console.OpenStandardInput();
            var handshake = new byte[4];
            input.ReadExactly(handshake);
            if (!handshake.AsSpan().SequenceEqual("OC01"u8))
                return 1;
            var header = new byte[12];
            input.ReadExactly(header);
            if (BinaryPrimitives.ReadUInt32LittleEndian(header.AsSpan(8)) != "synthetic.demo.token".Length)
                return 1;
            var bytes = new byte["synthetic.demo.token".Length];
            input.ReadExactly(bytes);
            return BinaryPrimitives.ReadUInt64LittleEndian(header) == 4102444800
                && Encoding.ASCII.GetString(bytes) == "synthetic.demo.token" ? 0 : 1;
        }
        var options = Parse(args);
        if (options is null)
        {
            Console.Error.WriteLine("Usage: AuthProbe baseline|calendar|files|people [--existing-grant|--static-grant] [--launch [--app-validation]|--token-only] [--interactive]");
            Console.Error.WriteLine("Set OPENCOMPANION_AUTH_CLIENT_ID. Interactive requests require a button click.");
            return 1;
        }
        var configuredClient = Environment.GetEnvironmentVariable("OPENCOMPANION_AUTH_CLIENT_ID");
        if (options.Desktop && string.IsNullOrEmpty(configuredClient))
            configuredClient = DefaultClientId;
        if (!Guid.TryParse(configuredClient, out var clientId)
            || clientId == Guid.Empty)
        {
            return Fail(options, "Set OPENCOMPANION_AUTH_CLIENT_ID to the registration you are authorized to test.");
        }
        if (options.Launch && !File.Exists(LaunchPath(options)))
        {
            return Fail(options, options.Desktop
                ? "The companion executable is missing. Keep the auth folder beside the companion executable."
                : "Build the matching debug app first, without tester-token, from the repository root.");
        }
        // A real HWND and message loop keep broker parenting independent of terminal hosting.
        using var parent = new BrokerParent(options.Interactive)
        {
            ShowInTaskbar = options.Interactive,
            Opacity = options.Interactive ? 1 : 0,
            Text = "OpenCompanion authentication demo",
            ClientSize = new Size(480, 150),
            StartPosition = FormStartPosition.CenterScreen
        };
        using var lifetime = new CancellationTokenSource();
        var explanation = new Label
        {
            Text = "Checking Windows sign-in silently. No token file will be created.",
            Location = new Point(20, 20),
            Size = new Size(440, 60)
        };
        var signIn = new Button { Text = "Sign in once", Location = new Point(20, 95), Size = new Size(140, 32), Enabled = false };
        parent.Controls.Add(explanation);
        parent.Controls.Add(signIn);
        var exitCode = 1;
        var interactiveAttempted = false;
        async Task Run(bool userInitiated)
        {
            signIn.Enabled = false;
            try
            {
                exitCode = await Probe(clientId, options, parent.Handle, userInitiated, lifetime.Token);
                if (!parent.IsDisposed)
                {
                    if (exitCode == 0 || !options.Interactive)
                    {
                        if (options.Desktop && exitCode != 0)
                            ShowDesktopFailure(parent, exitCode);
                        parent.Close();
                    }
                    else
                    {
                        explanation.Text = exitCode == 2 && !interactiveAttempted
                            ? "Windows could not acquire the token. You may try sign-in once. Registration or permission errors may still require owner action."
                            : "The token or Graph access check failed. The app was not launched. Signing in repeatedly will not repair missing permissions.";
                        signIn.Enabled = exitCode == 2 && !interactiveAttempted;
                    }
                }
            }
            catch (Exception exception)
            {
                // Never print exception messages, broker payloads or account identifiers.
                exitCode = 1;
                Write(new { stage = "harness", status = "failure", type = exception.GetType().Name });
                if (!parent.IsDisposed)
                {
                    if (options.Desktop)
                        ShowDesktopFailure(parent, exitCode);
                    parent.Close();
                }
            }
        }
        parent.Shown += async (_, _) => await Run(false);
        signIn.Click += async (_, _) =>
        {
            interactiveAttempted = true;
            await Run(true);
        };
        parent.FormClosed += (_, _) => lifetime.Cancel();
        Application.Run(parent);
        return exitCode;
    }

    private static int Fail(Options options, string message)
    {
        Console.Error.WriteLine(message);
        if (options.Desktop)
            MessageBox.Show(message, "OpenCompanion sign-in", MessageBoxButtons.OK, MessageBoxIcon.Error);
        return 1;
    }

    private static void ShowDesktopFailure(IWin32Window parent, int code)
    {
        var reason = code switch
        {
            2 => "Windows requires account interaction. Use the explicit sign-in flow or contact your administrator.",
            4 => "Windows returned a token that is unusable or expires too soon.",
            5 => "Windows could not acquire a token for the configured application. Check the Windows work account, application registration and tenant policy.",
            _ => "The authentication helper could not launch the companion."
        };
        MessageBox.Show(parent, reason + " No sample data will be shown.", "OpenCompanion sign-in",
            MessageBoxButtons.OK, MessageBoxIcon.Error);
    }

    private static async Task<int> Probe(Guid clientId, Options options, IntPtr window, bool userInitiated, CancellationToken lifetime)
    {
        var name = options.Scenario;
        var scenario = BuildScenario(name);
        var application = PublicClientApplicationBuilder.Create(clientId.ToString())
            .WithAuthority(AzureCloudInstance.AzurePublic, AadAuthorityAudience.AzureAdMultipleOrgs)
            .WithDefaultRedirectUri()
            .WithParentActivityOrWindow(() => window)
            .WithBroker(new BrokerOptions(BrokerOptions.OperatingSystems.Windows))
            .Build();
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(lifetime);
        timeout.CancelAfter(TimeSpan.FromSeconds(60));
        var scopes = options.StaticGrant ? ["https://graph.microsoft.com/.default"]
            : options.ExistingGrant ? ["User.Read"] : scenario.Scopes;
        AuthenticationResult result;
        try
        {
            result = userInitiated
                ? await application.AcquireTokenInteractive(scopes).WithParentActivityOrWindow(window).ExecuteAsync(timeout.Token)
                : await application.AcquireTokenSilent(scopes, PublicClientApplication.OperatingSystemAccount).ExecuteAsync(timeout.Token);
        }
        catch (MsalException exception)
        {
            Write(new
            {
                scenario = name,
                stage = userInitiated ? "interactive-token" : "silent-token",
                status = exception is MsalUiRequiredException ? "interaction-required" : "failed",
                code = SafeCode(exception.ErrorCode),
                type = exception.GetType().Name,
                hresult = $"0x{exception.HResult:X8}",
                aadsts = DiagnosticCodes(exception + (exception as MsalServiceException)?.ResponseBody),
                nativeCodes = Regex.Matches(exception + (exception as MsalServiceException)?.ResponseBody, @"\b0x[0-9a-fA-F]{8}\b")
                    .Select(match => match.Value).Distinct().ToArray()
            });
            return exception is MsalUiRequiredException ? 2 : 5;
        }
        var scopeSet = result.Scopes.Select(NormalizeGraphScope).ToHashSet(StringComparer.OrdinalIgnoreCase);
        Write(new
        {
            scenario = name,
            stage = userInitiated ? "interactive-token" : "silent-token",
            status = "success",
            source = result.AuthenticationResultMetadata.TokenSource.ToString(),
            requestMode = options.StaticGrant ? "static-grant" : options.ExistingGrant ? "User.Read-existing-grant" : "exact-scopes",
            reportedScopeCount = scopeSet.Count,
            requestedScopesReported = scenario.Scopes.All(scopeSet.Contains),
            unreportedRequestedScopes = scenario.Scopes.Where(scope => !scopeSet.Contains(scope)).ToArray(),
            brokerIdentityAvailable = BrokerObject(result.ClaimsPrincipal, result.TenantId, clientId.ToString()) is not null
        });
        if (options.TokenOnly)
            return 0;
        // The fixed Rust debug app retains its own account, throttle and access checks.
        // This explicit mode avoids duplicate probe traffic when observing real-app behavior.
        if (options.AppValidation)
            return await LaunchApp(options, result, application, scopes, lifetime);
        using var handler = new HttpClientHandler { AllowAutoRedirect = false };
        using var client = new HttpClient(handler) { Timeout = TimeSpan.FromSeconds(30) };
        // Response bodies and token text are never printed or written to files.
        using var accountRequest = Request(result.AccessToken, new Call("account", "me?$select=id"));
        using var accountResponse = await client.SendAsync(accountRequest, HttpCompletionOption.ResponseHeadersRead, timeout.Token);
        Write(new { scenario = name, stage = "account", http = (int)accountResponse.StatusCode });
        if (accountResponse.StatusCode != HttpStatusCode.OK)
            return 3;
        var failed = false;
        foreach (var call in scenario.Calls)
        {
            using var request = Request(result.AccessToken, call);
            using var response = await client.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, timeout.Token);
            var status = (int)response.StatusCode;
            Write(new { scenario = name, stage = call.Name, http = status });
            // Never send another request after authentication failure or throttling.
            if (status is 401 or 429 or 503)
                return 3;
            if ((status is < 200 or >= 300) && !(call.Name == "photo" && status == 404))
                failed = true;
        }
        if (failed)
            return 3;
        return options.Launch ? await LaunchApp(options, result, application, scopes, lifetime) : 0;
    }

    private static Guid? BrokerObject(ClaimsPrincipal? principal, string? tenantId, string clientId)
    {
        if (principal is null || !Guid.TryParse(tenantId, out var tenant) || tenant == Guid.Empty
            || !Guid.TryParse(clientId, out var expectedAudience) || expectedAudience == Guid.Empty)
            return null;
        var tenants = principal.FindAll("tid").Take(2).ToArray();
        var objects = principal.FindAll("oid").Take(2).ToArray();
        var audiences = principal.FindAll("aud").Take(2).ToArray();
        var issuers = principal.FindAll("iss").Take(2).ToArray();
        var expirations = principal.FindAll("exp").Take(2).ToArray();
        var now = DateTimeOffset.UtcNow.ToUnixTimeSeconds();
        return tenants.Length == 1 && Guid.TryParse(tenants[0].Value, out var claimTenant) && claimTenant == tenant
            && objects.Length == 1 && Guid.TryParse(objects[0].Value, out var objectId) && objectId != Guid.Empty
            && audiences.Length == 1 && Guid.TryParse(audiences[0].Value, out var audience)
            && audience == expectedAudience
            && issuers.Length == 1
            && (string.Equals(issuers[0].Value, $"https://sts.windows.net/{tenant:D}/", StringComparison.OrdinalIgnoreCase)
                || string.Equals(issuers[0].Value, $"https://login.microsoftonline.com/{tenant:D}/v2.0", StringComparison.OrdinalIgnoreCase))
            && expirations.Length == 1
            && long.TryParse(expirations[0].Value, System.Globalization.NumberStyles.None,
                System.Globalization.CultureInfo.InvariantCulture, out var expires)
            && expires > now
                ? objectId : null;
    }

    private static async Task<int> LaunchApp(Options options, AuthenticationResult result,
        IPublicClientApplication application, string[] scopes, CancellationToken lifetime)
    {
        var name = options.Scenario;
        if (!UsableForRust(result.AccessToken, result.ExpiresOn))
        {
            Write(new { scenario = name, stage = "launch", status = "token-unusable-or-expiring" });
            return 4;
        }
        var start = StartInfo(LaunchPath(options), result.AccessToken, options.Desktop, result.ExpiresOn);
        var objectId = options.Desktop ? BrokerObject(result.ClaimsPrincipal, result.TenantId, application.AppConfig.ClientId) : null;
        if (objectId is not null)
        {
            start.Environment["OPENCOMPANION_BROKER_OBJECT"] = objectId.Value.ToString("D");
            start.Environment["OPENCOMPANION_BROKER_TENANT"] = Guid.Parse(result.TenantId!).ToString("D");
            start.Environment["OPENCOMPANION_BROKER_ID_EXPIRES"] = result.ClaimsPrincipal!.FindFirst("exp")!.Value;
        }
        Process? process = null;
        try
        {
            process = Process.Start(start) ?? throw new InvalidOperationException("App start failed.");
            if (options.Desktop && !AllowSetForegroundWindow(checked((uint)process.Id)))
                Write(new { scenario = name, stage = "foreground", status = "not-granted" });
            if (options.Desktop)
                WriteHandshake(process.StandardInput.BaseStream);
            Write(new { scenario = name, stage = "launch", status = "started", pid = process.Id });
        }
        finally
        {
            start.Environment.Remove("OPENCOMPANION_DEV_TOKEN");
            start.Environment.Remove("OPENCOMPANION_BROKER_HANDOFF");
            start.Environment.Remove("OPENCOMPANION_BROKER_EXPIRES");
            start.Environment.Remove("OPENCOMPANION_BROKER_OBJECT");
            start.Environment.Remove("OPENCOMPANION_BROKER_TENANT");
            start.Environment.Remove("OPENCOMPANION_BROKER_ID_EXPIRES");
        }
        using (process)
        {
            if (!options.Desktop)
                return 0;
            var status = await RefreshWhileRunning(process, application, scopes, result, objectId, lifetime);
            if (status != 0)
                Write(new { scenario = name, stage = "renewal", status = "failed", code = status });
            // Closing the pipe invalidates the child's token and reports the failure.
            return 0;
        }
    }

    private static bool SameAccount(AuthenticationResult first, AuthenticationResult next)
    {
        var firstId = first.Account?.HomeAccountId?.Identifier;
        var nextId = next.Account?.HomeAccountId?.Identifier;
        return !string.IsNullOrEmpty(firstId)
            && string.Equals(firstId, nextId, StringComparison.OrdinalIgnoreCase)
            && !string.IsNullOrEmpty(first.TenantId)
            && string.Equals(first.TenantId, next.TenantId, StringComparison.OrdinalIgnoreCase);
    }

    private static async Task<int> RefreshWhileRunning(Process process, IPublicClientApplication application,
        string[] scopes, AuthenticationResult initial, Guid? objectId, CancellationToken lifetime)
    {
        var result = initial;
        var exited = process.WaitForExitAsync(lifetime);
        var retry = false;
        while (!process.HasExited)
        {
            var remaining = result.ExpiresOn - DateTimeOffset.UtcNow;
            var delay = retry ? TimeSpan.FromSeconds(30)
                : remaining <= TimeSpan.Zero ? TimeSpan.Zero
                : remaining - TimeSpan.FromTicks(Math.Min(TimeSpan.FromMinutes(5).Ticks, remaining.Ticks / 2));
            if (retry && remaining > TimeSpan.Zero && delay > remaining)
                delay = remaining;
            if (await Task.WhenAny(Task.Delay(delay, lifetime), exited) == exited)
                return 0;
            lifetime.ThrowIfCancellationRequested();
            AuthenticationResult next;
            try
            {
                using var timeout = CancellationTokenSource.CreateLinkedTokenSource(lifetime);
                timeout.CancelAfter(TimeSpan.FromSeconds(60));
                var acquisition = application.AcquireTokenSilent(scopes, initial.Account ?? PublicClientApplication.OperatingSystemAccount)
                    .WithForceRefresh(true).ExecuteAsync(timeout.Token);
                if (await Task.WhenAny(acquisition, exited) == exited)
                {
                    timeout.Cancel();
                    try { await acquisition; }
                    catch (OperationCanceledException) { }
                    catch (MsalException) { }
                    return 0;
                }
                next = await acquisition;
            }
            catch (MsalUiRequiredException)
            {
                return 2;
            }
            catch (MsalException exception)
            {
                Write(new { stage = "renewal", status = "retry", type = exception.GetType().Name });
                retry = true;
                continue;
            }
            catch (OperationCanceledException) when (!lifetime.IsCancellationRequested)
            {
                Write(new { stage = "renewal", status = "retry", type = "timeout" });
                retry = true;
                continue;
            }
            if (!SameAccount(initial, next)
                || (objectId is not null && BrokerObject(next.ClaimsPrincipal, next.TenantId, application.AppConfig.ClientId) != objectId))
                return 5;
            if (!UsableForRust(next.AccessToken, next.ExpiresOn))
                return 4;
            try
            {
                await WriteRenewal(process.StandardInput.BaseStream, next.AccessToken, next.ExpiresOn, lifetime);
            }
            catch (IOException) when (process.HasExited)
            {
                return 0;
            }
            result = next;
            retry = false;
        }
        return 0;
    }

    private static async Task WriteRenewal(Stream stream, string token, DateTimeOffset expires, CancellationToken lifetime)
    {
        var bytes = Encoding.ASCII.GetBytes(token);
        try
        {
            var header = new byte[12];
            BinaryPrimitives.WriteUInt64LittleEndian(header, checked((ulong)expires.ToUnixTimeSeconds()));
            BinaryPrimitives.WriteUInt32LittleEndian(header.AsSpan(8), checked((uint)bytes.Length));
            await stream.WriteAsync(header, lifetime);
            await stream.WriteAsync(bytes, lifetime);
            await stream.FlushAsync(lifetime);
        }

        finally
        {
            CryptographicOperations.ZeroMemory(bytes);
        }
    }

    private static void WriteHandshake(Stream stream)
    {
        stream.Write("OC01"u8);
        stream.Flush();
    }

    private static Options? Parse(string[] args)
    {
        if (args is ["--desktop", var app] && Names.Contains(app) && app != "baseline")
            return new Options(app, false, true, true, false, true, false, Desktop: true);
        if (args.Length == 0 || !Names.Contains(args[0]))
            return null;
        var flags = args.Skip(1).ToHashSet(StringComparer.Ordinal);
        if (flags.Count != args.Length - 1
            || flags.Except(["--existing-grant", "--static-grant", "--launch", "--interactive", "--app-validation", "--token-only"]).Any())
            return null;
        var options = new Options(args[0], flags.Contains("--existing-grant"), flags.Contains("--static-grant"),
            flags.Contains("--launch"), flags.Contains("--interactive"), flags.Contains("--app-validation"), flags.Contains("--token-only"));
        return (options.ExistingGrant && options.StaticGrant)
            || (options.Scenario == "baseline" && options.Launch)
            || (options.AppValidation && !options.Launch)
            || (options.TokenOnly && options.Launch)
            || (options.StaticGrant && (options.Interactive || (options.Launch && !options.AppValidation))) ? null : options;
    }

    private static string LaunchPath(Options options) => options.Desktop
        ? Path.GetFullPath(Path.Combine(AppContext.BaseDirectory, "..", options.Scenario + ".exe"))
        : Path.Combine(Environment.CurrentDirectory, "target", "x86_64-pc-windows-msvc", "debug", options.Scenario + ".exe");

    private static string NormalizeGraphScope(string scope)
    {
        const string prefix = "https://graph.microsoft.com/";
        return scope.StartsWith(prefix, StringComparison.OrdinalIgnoreCase) ? scope[prefix.Length..] : scope;
    }

    private static bool UsableForRust(string token, DateTimeOffset expires) =>
        token.Length is > 0 and <= 16 * 1024
        && token.All(character => char.IsAsciiLetterOrDigit(character) || character is '-' or '_' or '.')
        && expires > DateTimeOffset.UtcNow.AddMinutes(2);

    private static ProcessStartInfo StartInfo(string executable, string token, bool desktop = false, DateTimeOffset? expires = null)
    {
        var start = new ProcessStartInfo(executable)
        {
            UseShellExecute = false,
            RedirectStandardInput = desktop,
            WorkingDirectory = desktop ? Path.GetDirectoryName(executable)! : Environment.CurrentDirectory
        };
        start.Environment["OPENCOMPANION_DEV_TOKEN"] = token;
        start.Environment.Remove("OPENCOMPANION_BROKER_HANDOFF");
        start.Environment.Remove("OPENCOMPANION_BROKER_EXPIRES");
        start.Environment.Remove("OPENCOMPANION_BROKER_OBJECT");
        start.Environment.Remove("OPENCOMPANION_BROKER_TENANT");
        start.Environment.Remove("OPENCOMPANION_BROKER_ID_EXPIRES");
        if (desktop)
        {
            start.Environment["OPENCOMPANION_BROKER_HANDOFF"] = "1";
            start.Environment["OPENCOMPANION_BROKER_EXPIRES"] = (expires ?? throw new ArgumentNullException(nameof(expires)))
                .ToUnixTimeSeconds().ToString(System.Globalization.CultureInfo.InvariantCulture);
        }
        return start;
    }

    private static HttpRequestMessage Request(string token, Call call)
    {
        var message = new HttpRequestMessage(call.Body is null ? HttpMethod.Get : HttpMethod.Post,
            new Uri(new Uri("https://graph.microsoft.com/v1.0/"), call.Path));
        message.Headers.Authorization = new AuthenticationHeaderValue("Bearer", token);
        message.Headers.TryAddWithoutValidation("Prefer", "odata.maxpagesize=1");
        if (call.Body is not null)
            message.Content = new StringContent(call.Body, Encoding.UTF8, "application/json");
        return message;
    }

    private static Scenario BuildScenario(string name)
    {
        var start = DateTime.UtcNow.Date;
        var calendar = $"me/calendarView?startDateTime={start:yyyy-MM-ddTHH:mm:ssZ}&endDateTime={start.AddDays(1):yyyy-MM-ddTHH:mm:ssZ}&$select=id&$top=1";
        return name switch
        {
            "baseline" => new(name, ["User.Read"], []),
            "calendar" => new(name, ["User.Read", "Calendars.Read"],
                [new("calendar-view", calendar), Search("event", "meeting"),
                 new("calendar-delta", $"me/calendarView/delta?startDateTime={start:yyyy-MM-ddTHH:mm:ssZ}&endDateTime={start.AddDays(1):yyyy-MM-ddTHH:mm:ssZ}")]),
            "files" => new(name, ["User.Read", "Files.Read.All", "Sites.Read.All", "People.Read"],
                [Search("driveItem", "filetype:docx"), new("used-feed", "me/insights/used?$top=1"),
                 new("people-filter", "me/people?$select=id&$top=1")]),
            "people" => new(name, ["User.Read", "People.Read", "ProfilePhoto.Read.All", "Calendars.ReadBasic"],
                [new("people-feed", "me/people?$select=id&$top=1"), Search("person", "alex"),
                 new("photo", "me/photo/$value"),
                 new("calendar-basic", calendar)]),
            _ => throw new ArgumentOutOfRangeException(nameof(name))
        };
    }

    private static Call Search(string entity, string query) => new($"search-{entity}", "search/query",
        JsonSerializer.Serialize(new
        {
            requests = new[] { new { entityTypes = new[] { entity }, query = new { queryString = query }, size = 1, fields = new[] { "id" } } }
        }));

    private static string[] DiagnosticCodes(string text) => Regex.Matches(text, @"\bAADSTS\d+\b")
        .Select(match => match.Value).Distinct().ToArray();

    private static string SafeCode(string text) => Regex.IsMatch(text, @"\A[a-zA-Z0-9_-]{1,80}\z")
        ? text : "unclassified";

    private static void Write(object value) => Console.WriteLine(JsonSerializer.Serialize(value));

    private static int SelfTest()
    {
        static void Check(bool condition)
        {
            if (!condition)
                throw new InvalidOperationException("Probe self-test failed.");
        }
        var tenant = Guid.Parse("00000000-0000-4000-8000-000000000001");
        var objectId = Guid.Parse("00000000-0000-4000-8000-000000000002");
        const string clientId = "00000000-0000-4000-8000-000000000003";
        ClaimsPrincipal Principal(params Claim[] claims) => new(new ClaimsIdentity(claims.Concat([
            new Claim("aud", clientId),
            new Claim("iss", $"https://sts.windows.net/{tenant:D}/"),
            new Claim("exp", DateTimeOffset.UtcNow.AddMinutes(10).ToUnixTimeSeconds().ToString(System.Globalization.CultureInfo.InvariantCulture))
        ])));
        Check(BrokerObject(Principal(new Claim("tid", tenant.ToString()), new Claim("oid", objectId.ToString())), tenant.ToString(), clientId) == objectId);
        Check(BrokerObject(Principal(new Claim("tid", tenant.ToString()), new Claim("oid", objectId.ToString())), tenant.ToString(), objectId.ToString()) is null);
        Check(BrokerObject(Principal(new Claim("tid", tenant.ToString()), new Claim("oid", objectId.ToString())), tenant.ToString(), Guid.Empty.ToString()) is null);
        Check(BrokerObject(Principal(new Claim("tid", objectId.ToString()), new Claim("oid", objectId.ToString())), tenant.ToString(), clientId) is null);
        Check(BrokerObject(Principal(new Claim("tid", tenant.ToString())), tenant.ToString(), clientId) is null);
        Check(BrokerObject(Principal(new Claim("tid", tenant.ToString()), new Claim("oid", objectId.ToString()), new Claim("oid", objectId.ToString())), tenant.ToString(), clientId) is null);
        Check(BrokerObject(Principal(new Claim("tid", tenant.ToString()), new Claim("oid", "invalid")), tenant.ToString(), clientId) is null);
        Check(BrokerObject(Principal(new Claim("tid", tenant.ToString()), new Claim("oid", objectId.ToString()), new Claim("aud", clientId)), tenant.ToString(), clientId) is null);
        Check(BrokerObject(Principal(new Claim("tid", tenant.ToString()), new Claim("oid", objectId.ToString()), new Claim("exp", "1")), tenant.ToString(), clientId) is null);
        Check(DiagnosticCodes("account=not-for-output AADSTS65002 trace=private AADSTS65002")
            .SequenceEqual(["AADSTS65002"]));
        Check(DiagnosticCodes("access_token=not-for-output").Length == 0);
        Check(SafeCode("invalid_client") == "invalid_client");
        Check(SafeCode("0xCAA20002") == "0xCAA20002");
        Check(SafeCode("-2147024809") == "-2147024809");
        Check(SafeCode("private@example.invalid") == "unclassified");
        Check(SafeCode(new string('a', 81)) == "unclassified");
        Check(Parse(["calendar", "--launch", "--existing-grant"]) is { Launch: true, ExistingGrant: true });
        Check(Parse(["people", "--interactive"]) is { Interactive: true });
        Check(Parse(["files", "--static-grant"]) is { StaticGrant: true });
        Check(Parse(["files", "--static-grant", "--token-only"]) is { StaticGrant: true, TokenOnly: true });
        Check(Parse(["files", "--token-only", "--launch"]) is null);
        Check(Parse(["files", "--static-grant", "--launch"]) is null);
        Check(Parse(["files", "--static-grant", "--launch", "--app-validation"]) is { AppValidation: true, Launch: true, StaticGrant: true });
        Check(Parse(["files", "--app-validation"]) is null);
        Check(Parse(["files", "--static-grant", "--launch", "--app-validation", "--interactive"]) is null);
        Check(Parse(["calendar", "--existing-grant", "--static-grant"]) is null);
        Check(Parse(["baseline", "--launch"]) is null);
        Check(Parse(["calendar", "--interactive", "--interactive"]) is null);
        Check(Parse(["..\\other", "--launch"]) is null);
        Check(Parse(["--desktop", "files"]) is { Desktop: true, StaticGrant: true, AppValidation: true, Launch: true, Interactive: false });
        Check(Parse(["--desktop", "baseline"]) is null);
        Check(Parse(["--desktop", "..\\other"]) is null);
        Check(Parse(["--desktop", "files", "--interactive"]) is null);
        var desktop = Parse(["--desktop", "files"])!;
        Check(LaunchPath(desktop) == Path.GetFullPath(Path.Combine(AppContext.BaseDirectory, "..", "files.exe")));
        Check(NormalizeGraphScope("https://graph.microsoft.com/User.Read") == "User.Read");
        Check(NormalizeGraphScope("User.Read") == "User.Read");
        var future = DateTimeOffset.UtcNow.AddMinutes(10);
        Check(UsableForRust("synthetic.demo.token", future));
        Check(!UsableForRust("synthetic\r\nheader", future));
        Check(!UsableForRust(new string('a', 16 * 1024 + 1), future));
        Check(!UsableForRust("synthetic.demo.token", DateTimeOffset.UtcNow));
        foreach (var name in Names)
        {
            var scenario = BuildScenario(name);
            foreach (var call in scenario.Calls.Prepend(new Call("account", "me?$select=id")))
            {
                using var request = Request("synthetic-value", call);
                Check(request.RequestUri!.Scheme == "https"
                    && request.RequestUri.Host == "graph.microsoft.com"
                    && request.RequestUri.AbsolutePath.StartsWith("/v1.0/", StringComparison.Ordinal));
                Check((call.Body is null) == (request.Method == HttpMethod.Get));
                if (call.Body is not null)
                {
                    using var json = JsonDocument.Parse(call.Body);
                    Check(json.RootElement.GetProperty("requests")[0].GetProperty("size").GetInt32() == 1);
                }
            }
        }
        var before = Environment.GetEnvironmentVariable("OPENCOMPANION_DEV_TOKEN");
        var markerBefore = Environment.GetEnvironmentVariable("OPENCOMPANION_BROKER_HANDOFF");
        var desktopChild = StartInfo(LaunchPath(desktop), "synthetic.demo.token", desktop: true, expires: future);
        Check(desktopChild.Environment["OPENCOMPANION_BROKER_HANDOFF"] == "1");
        Check(desktopChild.Environment["OPENCOMPANION_BROKER_EXPIRES"] == future.ToUnixTimeSeconds().ToString(System.Globalization.CultureInfo.InvariantCulture));
        Check(desktopChild.ArgumentList.Count == 0 && desktopChild.Arguments.Length == 0);
        Check(Environment.GetEnvironmentVariable("OPENCOMPANION_BROKER_HANDOFF") == markerBefore);
        desktopChild.Environment.Remove("OPENCOMPANION_DEV_TOKEN");
        desktopChild.Environment.Remove("OPENCOMPANION_BROKER_HANDOFF");
        desktopChild.Environment.Remove("OPENCOMPANION_BROKER_EXPIRES");
        var pipeChild = StartInfo(Environment.ProcessPath!, "synthetic.demo.token", desktop: true,
            expires: DateTimeOffset.FromUnixTimeSeconds(4102444800));
        if (Path.GetFileNameWithoutExtension(pipeChild.FileName).Equals("dotnet", StringComparison.OrdinalIgnoreCase))
            pipeChild.ArgumentList.Add(typeof(Program).Assembly.Location);
        pipeChild.ArgumentList.Add("--refresh-pipe-self-test");
        using (var process = Process.Start(pipeChild) ?? throw new InvalidOperationException("Pipe self-test child did not start."))
        {
            WriteHandshake(process.StandardInput.BaseStream);
            WriteRenewal(process.StandardInput.BaseStream, "synthetic.demo.token",
                DateTimeOffset.FromUnixTimeSeconds(4102444800), CancellationToken.None).GetAwaiter().GetResult();
            process.StandardInput.Close();
            if (!process.WaitForExit(15000))
            {
                process.Kill(entireProcessTree: true);
                throw new TimeoutException("Pipe self-test child timed out.");
            }
            Check(process.ExitCode == 0);
        }
        var child = StartInfo(Environment.ProcessPath!, "synthetic.demo.token");
        Check(!child.Environment.ContainsKey("OPENCOMPANION_BROKER_HANDOFF"));
        Check(!child.Environment.ContainsKey("OPENCOMPANION_BROKER_EXPIRES"));
        if (Path.GetFileNameWithoutExtension(child.FileName).Equals("dotnet", StringComparison.OrdinalIgnoreCase))
            child.ArgumentList.Add(typeof(Program).Assembly.Location);
        child.ArgumentList.Add("--handoff-self-test");
        child.RedirectStandardOutput = true;
        child.RedirectStandardError = true;
        using (var process = Process.Start(child) ?? throw new InvalidOperationException("Self-test child did not start."))
        {
            var output = process.StandardOutput.ReadToEndAsync();
            var error = process.StandardError.ReadToEndAsync();
            if (!process.WaitForExit(15000))
            {
                process.Kill(entireProcessTree: true);
                throw new TimeoutException("Self-test child timed out.");
            }
            Check(process.ExitCode == 0 && output.GetAwaiter().GetResult().Length == 0
                && error.GetAwaiter().GetResult().Length == 0);
        }
        child.Environment.Remove("OPENCOMPANION_DEV_TOKEN");
        Check(Environment.GetEnvironmentVariable("OPENCOMPANION_DEV_TOKEN") == before);
        Write(new { stage = "self-test", status = "passed" });
        return 0;
    }
}
