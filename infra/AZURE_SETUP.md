# Azure Provisioning & GitHub Actions OIDC Setup Guide

This guide provisions **Azure SQL Database (Free Serverless)** + **Azure Container Apps (Consumption)** in your Azure subscription and configures passwordless **GitHub Actions OIDC** deployments from **GHCR** (`ghcr.io/<your-github-owner>/badminton-openskill`).

- **Live Production URL**: `https://shuttleskill.org`

---

## 1. Prerequisites

- Azure CLI (`az`) logged in with Owner or Contributor + User Access Administrator on your Azure subscription.
- GitHub CLI (`gh`) or repository admin access to your GitHub repository.

```bash
az login
az account set --subscription "<YOUR_AZURE_SUBSCRIPTION_ID>"
```

---

## 2. Provision Azure Resources (`infra/main.bicep`)

Choose a region (e.g., `eastus2` or `centralus`), a globally unique `sqlServerName`, and a strong `sqlAdminPassword` (24+ random characters):

```bash
RG="rg-badminton-openskill"
LOCATION="centralus"
SQL_SERVER="<YOUR_UNIQUE_SQL_SERVER_NAME>"

az group create --name "$RG" --location "$LOCATION"

# Initial bootstrap (before the first GHCR image exists):
#   containerImage="mcr.microsoft.com/azuredocs/containerapps-helloworld:latest"
#   enableHealthProbes=false
# Once your first release image is pushed and made Public on GHCR, re-run with
# the GHCR image and enableHealthProbes=true.
az deployment group create \
  --resource-group "$RG" \
  --template-file infra/main.bicep \
  --parameters \
    location="$LOCATION" \
    sqlServerName="$SQL_SERVER" \
    sqlAdminLogin="sqladmin" \
    sqlAdminPassword="<STRONG_SQL_PASSWORD>" \
    containerImage="ghcr.io/markovarghese/badminton-openskill:1.0.0" \
    enableHealthProbes=true
```

> [!NOTE]
> Make sure the GHCR package `ghcr.io/markovarghese/badminton-openskill` is set to **Public** (in GitHub → Packages → Package settings) so Azure Container Apps can pull images without registry credentials.
>
> **Network & SQL Auth Note:** Because the Container Apps Consumption environment does not use a dedicated VNet/Private Endpoint, `infra/main.bicep` enables `AllowAllWindowsAzureIps` (`0.0.0.0–0.0.0.0`) with `MSSQL_ENCRYPT=strict` and `minimalTlsVersion: '1.2'`. For production hardening beyond the free Consumption tier, consider creating a least-privilege database user (or Entra ID Managed Identity) instead of `sqladmin`.

---

## 3. Configure GitHub Actions OIDC Federated Identity (Zero Long-Lived Secrets)

Create a Microsoft Entra ID App Registration + Service Principal scoped strictly to `rg-badminton-openskill`:

```bash
SUB_ID="<YOUR_AZURE_SUBSCRIPTION_ID>"
RG="rg-badminton-openskill"
APP_NAME="gha-badminton-openskill-deploy"

APP_ID=$(az ad app create --display-name "$APP_NAME" --query appId -o tsv)
SP_ID=$(az ad sp create --id "$APP_ID" --query id -o tsv)
TENANT_ID=$(az account show --query tenantId -o tsv)

az role assignment create \
  --assignee-object-id "$SP_ID" \
  --assignee-principal-type ServicePrincipal \
  --role Contributor \
  --scope "/subscriptions/$SUB_ID/resourceGroups/$RG"
```

Add a federated credential allowing GitHub Actions on `<your-owner>/badminton-openskill` (`main`, used by both `release-please.yml` `workflow_call` releases and manual `workflow_dispatch` deploys) to request short-lived OIDC tokens:

```bash
# GitHub OIDC presents the immutable owner/repo ID subject format on newer repos:
#   repo:<owner>@<owner_id>/<repo>@<repo_id>:ref:refs/heads/main
# (Check the exact subject in any Azure Login OIDC error if migrating to a new repo.)
az ad app federated-credential create --id "$APP_ID" --parameters '{
  "name": "github-main-immutable",
  "issuer": "https://token.actions.githubusercontent.com",
  "subject": "repo:<OWNER>@<OWNER_ID>/<REPO>@<REPO_ID>:ref:refs/heads/main",
  "description": "GitHub Actions deploy from main (release-please workflow_call & workflow_dispatch)",
  "audiences": ["api://AzureADTokenExchange"]
}'
```

Set the GitHub Repository Secrets and Variables:

```bash
gh secret set AZURE_CLIENT_ID --body "$APP_ID"
gh secret set AZURE_TENANT_ID --body "$TENANT_ID"
gh variable set AZURE_SUBSCRIPTION_ID --body "$SUB_ID"
gh variable set AZURE_RESOURCE_GROUP --body "$RG"
gh variable set AZURE_CONTAINER_APP_NAME --body "badminton-openskill"
```

Enable Release PR creation for `release-please`:
- In GitHub, open **Settings → Actions → General → Workflow permissions**, check **"Allow GitHub Actions to create and approve pull requests"**, and click **Save**.

---

## 4. Initial Database Migration & Full `16feathers.org` Backfill

Because the web container is read-only and serves traffic 100% from memory, run the one-time full backfill (~25 minutes at a polite 2–3 req/sec) against Azure SQL after temporarily allowing your workstation IP on the Azure SQL firewall:

```bash
MY_IP=$(curl -s https://api.ipify.org)
az sql server firewall-rule create \
  --resource-group "$RG" \
  --server "$SQL_SERVER" \
  --name "WorkstationBackfill" \
  --start-ip-address "$MY_IP" \
  --end-ip-address "$MY_IP"

export MSSQL_CONNECTION_STRING="Server=tcp:${SQL_SERVER}.database.windows.net,1433;Initial Catalog=badminton_openskill;User ID=sqladmin;Password=<STRONG_SQL_PASSWORD>;Encrypt=Strict;TrustServerCertificate=False;"

# 1. Apply T-SQL schema migrations
cargo run --release --bin badminton-openskill -- migrate

# 2. Import repo-managed club CSVs
cargo run --release --bin badminton-openskill -- import-csv --data-dir ./data

# 3. Run full polite 16feathers.org sync & OpenSkill replay
cargo run --release --bin badminton-openskill -- sync --force

# 4. Remove temporary workstation firewall rule
az sql server firewall-rule delete \
  --resource-group "$RG" \
  --server "$SQL_SERVER" \
  --name "WorkstationBackfill"
```

After the backfill completes, restart the Container App revision (or deploy a release) so it hydrates `Arc<RankingsCache>` from Azure SQL once and lets Azure SQL Free Serverless auto-pause after 60 minutes of inactivity.

---

## 5. SemVer Releases (`release-please`)

1. Merge commits using Conventional Commits (`feat: ...`, `fix: ...`) into `main`.
2. `release-please.yml` automatically maintains a Release PR bumping `Cargo.toml`, `frontend/package.json`, and `CHANGELOG.md`.
3. Merging the Release PR creates tag `vX.Y.Z` + a GitHub Release, and `release-please.yml` automatically invokes `deploy.yml` via `workflow_call` (with scoped `packages: write` + `id-token: write` permissions) to build/push the multi-stage container to `ghcr.io/markovarghese/badminton-openskill` and update the Azure Container App via OIDC. Manual redeploys or rollbacks remain available via `workflow_dispatch` on `deploy.yml`.

---

## 6. Custom Domain (`shuttleskill.org`) & Managed TLS Certificate

The production Container App is served at **`https://shuttleskill.org`** using Cloudflare DNS + an Azure Container Apps free auto-renewing Managed TLS Certificate:

1. **Cloudflare DNS records (`shuttleskill.org`)**:
   - `A` record for `@` → Container Apps Environment Static IP (`az containerapp env show -n cae-badminton-openskill -g rg-badminton-openskill --query properties.staticIp -o tsv`), set to **DNS only (Gray cloud)** so Azure's HTTP validation (`/.well-known/pki-validation/...`) succeeds on issuance and annual auto-renewal.
   - `TXT` record for `asuid` → Container App `customDomainVerificationId` (`az containerapp show -n badminton-openskill -g rg-badminton-openskill --query properties.customDomainVerificationId -o tsv`).
   - *(Optional `www` redirect)*: Proxied `AAAA` record for `www` → `100::` with a Cloudflare 301 Redirect Rule from `www.shuttleskill.org` to `https://shuttleskill.org` preserving path and query string.
2. **Bind custom domain & Managed Certificate**:
   ```bash
   az containerapp hostname add \
     --hostname shuttleskill.org \
     --resource-group rg-badminton-openskill \
     --name badminton-openskill

   az containerapp hostname bind \
     --hostname shuttleskill.org \
     --resource-group rg-badminton-openskill \
     --name badminton-openskill \
     --environment cae-badminton-openskill \
     --validation-method HTTP
   ```
3. **Deployment note**: Normal CI/CD releases (`deploy.yml` via `az containerapp update --image ...`) preserve the custom domain and certificate binding. If re-running `infra/main.bicep` directly, verify the custom domain binding remains attached afterward.

---

## 7. Cloudflare Web Analytics (Optional, Cookieless)

Because `shuttleskill.org` uses **DNS only (Gray cloud)** for Azure Managed TLS renewal, Cloudflare's automatic edge proxy injection does not run. Instead, the server supports runtime injection of the official cookieless Cloudflare Web Analytics JS beacon via `CF_WEB_ANALYTICS_TOKEN` (no token is baked into the public Docker image, and CSP stays locked down to `'self'` whenever unset):

1. In the **Cloudflare Dashboard**, open **Analytics & Logs → Web Analytics → Add a site**.
2. Enter `shuttleskill.org` and choose the **JS Snippet** setup (since DNS is grey-clouded).
3. Copy the 32-character `token` value from the generated `data-cf-beacon='{"token": "<TOKEN>"}'` snippet.
4. Enable it on Azure Container Apps (no image rebuild required once deployed):
   ```bash
   az containerapp update \
     --name badminton-openskill \
     --resource-group rg-badminton-openskill \
     --set-env-vars "CF_WEB_ANALYTICS_TOKEN=<YOUR_CF_TOKEN>"
   ```
   When set, the server automatically injects the `<script defer src="https://static.cloudflareinsights.com/beacon.min.js" ...>` tag into `index.html` at startup and extends the `Content-Security-Policy` header (`script-src` and `connect-src`) for Cloudflare Insights. To disable analytics, set `CF_WEB_ANALYTICS_TOKEN=""`.
