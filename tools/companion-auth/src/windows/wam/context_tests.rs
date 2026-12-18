use super::*;

#[test]
#[ignore = "Authorized silent native WAM diagnosis; no question or interactive request"]
fn authorized_native_request_context() -> Result<()> {
    probe(Context::Default)
}

#[test]
#[ignore = "Authorized silent native WAM diagnosis; no question or account rotation"]
fn authorized_existing_account_context() -> Result<()> {
    probe(Context::Pinned)
}

#[test]
#[ignore = "Authorized silent native WAM refresh; no question or interactive request"]
fn authorized_resource_refresh_context() -> Result<()> {
    probe(Context::Refresh)
}

#[test]
#[ignore = "Authorized silent native WAM scope comparison; same client and resource"]
fn authorized_scope_context() -> Result<()> {
    probe(Context::Scope)
}

#[test]
#[ignore = "Authorized silent native WAM returned-provider comparison; same client"]
fn authorized_returned_provider_context() -> Result<()> {
    probe(Context::ReturnedProvider)
}

#[test]
#[ignore = "Authorized silent native WAM verified-tenant comparison; same account"]
fn authorized_verified_tenant_context() -> Result<()> {
    probe(Context::Tenant)
}

#[derive(Clone, Copy)]
enum Context {
    Default,
    Pinned,
    Refresh,
    Scope,
    ReturnedProvider,
    Tenant,
}

fn probe(context: Context) -> Result<()> {
    assert_eq!(
        std::env::var("OPENCOMPANION_LIVE_WORKIQ").as_deref(),
        Ok("1")
    );
    let mut broker = Broker::workiq(super::super::WORKIQ_CLIENT_ID)?;
    if matches!(context, Context::Scope | Context::ReturnedProvider) {
        let provider = if matches!(context, Context::ReturnedProvider) {
            let current = broker.request.WebAccountProvider()?;
            std::println!(
                "provider_id_matches_lookup={}",
                &current.Id()? == h!("https://login.windows.net")
            );
            wait(
                WebAuthenticationCoreManager::FindAccountProviderWithAuthorityAsync(
                    &current.Id()?,
                    h!("organizations"),
                )?,
                None,
                None,
                None,
            )?
        } else {
            broker.request.WebAccountProvider()?
        };
        broker.request = WebTokenRequest::Create(
            &provider,
            h!("api://workiq.svc.cloud.microsoft/.default"),
            &HSTRING::from(super::super::WORKIQ_CLIENT_ID),
        )?;
        broker
            .request
            .Properties()?
            .Insert(h!("wam_compat"), h!("2.0"))?;
    }
    if matches!(context, Context::Refresh) {
        broker
            .request
            .Properties()?
            .Insert(h!("forcerefresh"), h!("true"))?;
    }
    if matches!(context, Context::Pinned | Context::Tenant) {
        let mut graph = Broker::new(super::super::DEFAULT_CLIENT_ID)?;
        let credential = graph.acquire(false, None, None).map_err(|_| invalid())?;
        broker.account.clone_from(&graph.account);
        broker.owner = Some(credential.owner);
        std::println!("graph_identity_verified=true existing_account_pinned=true");
        if matches!(context, Context::Tenant) {
            let authority = alloc::format!(
                "https://login.microsoftonline.com/{}/",
                credential.owner.tenant()
            );
            broker
                .request
                .Properties()?
                .Insert(h!("authority"), &HSTRING::from(authority))?;
            broker
                .request
                .Properties()?
                .Insert(h!("validateAuthority"), h!("yes"))?;
        }
    }
    let result = broker.silent(None, None)?;
    std::println!("native_status={}", result.ResponseStatus()?.0);
    if let Ok(error) = result.ResponseError() {
        std::println!("native_error=0x{:08X}", error.ErrorCode()?);
        let message = error.ErrorMessage()?.to_string();
        for suffix in message.split("AADSTS").skip(1) {
            let code: alloc::string::String = suffix
                .chars()
                .take_while(char::is_ascii_digit)
                .take(9)
                .collect();
            if !code.is_empty() && code.len() <= 8 {
                std::println!("aadsts={code}");
            }
        }
    }
    assert_eq!(result.ResponseStatus()?, WebTokenRequestStatus::Success);
    Ok(())
}
