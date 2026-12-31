targetScope = 'resourceGroup'

@description('Azure region for all resources')
param location string = resourceGroup().location

@description('Base name prefix for Azure resources')
param appName string = 'badminton-openskill'

@description('Container image to deploy from GHCR (required so re-running Bicep never downgrades production)')
param containerImage string

@description('Globally unique Azure SQL Server name (lowercase alphanumeric and hyphens)')
param sqlServerName string

@description('Azure SQL Database name')
param sqlDatabaseName string = 'badminton_openskill'

@description('Azure SQL administrator login username')
param sqlAdminLogin string = 'sqladmin'

@secure()
@description('Azure SQL administrator login password')
param sqlAdminPassword string

@description('Auto-pause delay in minutes for Azure SQL Free Serverless (60 minutes minimum)')
@minValue(60)
param sqlAutoPauseDelayMinutes int = 60

@description('Enable HTTP health probes on /api/health:8080 (set false only during initial placeholder bootstrap before the app image is pushed to GHCR)')
param enableHealthProbes bool = true

@description('Optional Cloudflare Web Analytics site token (enables cookieless beacon and CSP allowlist when set)')
param cfWebAnalyticsToken string = ''

var logAnalyticsName = 'law-${appName}'
var containerEnvName = 'cae-${appName}'

resource logAnalytics 'Microsoft.OperationalInsights/workspaces@2026-03-01' = {
  name: logAnalyticsName
  location: location
  properties: {
    sku: {
      name: 'PerGB2018'
    }
    retentionInDays: 30
    workspaceCapping: {
      dailyQuotaGb: 1
    }
  }
}

resource sqlServer 'Microsoft.Sql/servers@2023-08-01-preview' = {
  name: sqlServerName
  location: location
  properties: {
    administratorLogin: sqlAdminLogin
    administratorLoginPassword: sqlAdminPassword
    version: '12.0'
    minimalTlsVersion: '1.2'
    publicNetworkAccess: 'Enabled'
  }
}

resource sqlAllowAzureServices 'Microsoft.Sql/servers/firewallRules@2023-08-01-preview' = {
  parent: sqlServer
  name: 'AllowAllWindowsAzureIps'
  properties: {
    startIpAddress: '0.0.0.0'
    endIpAddress: '0.0.0.0'
  }
}

resource sqlDatabase 'Microsoft.Sql/servers/databases@2023-08-01-preview' = {
  parent: sqlServer
  name: sqlDatabaseName
  location: location
  sku: {
    name: 'GP_S_Gen5'
    tier: 'GeneralPurpose'
    family: 'Gen5'
    capacity: 1
  }
  properties: {
    collation: 'SQL_Latin1_General_CP1_CI_AS'
    maxSizeBytes: 34359738368 // 32 GiB free limit cap
    minCapacity: json('0.5')
    autoPauseDelay: sqlAutoPauseDelayMinutes
    useFreeLimit: true
    freeLimitExhaustionBehavior: 'AutoPause'
  }
}

resource containerAppsEnv 'Microsoft.App/managedEnvironments@2026-07-01' = {
  name: containerEnvName
  location: location
  properties: {
    appLogsConfiguration: {
      destination: 'log-analytics'
      logAnalyticsConfiguration: {
        customerId: logAnalytics.properties.customerId
        sharedKey: logAnalytics.listKeys().primarySharedKey
      }
    }
  }
}

resource containerApp 'Microsoft.App/containerApps@2026-07-01' = {
  name: appName
  location: location
  properties: {
    managedEnvironmentId: containerAppsEnv.id
    configuration: {
      activeRevisionsMode: 'Single'
      ingress: {
        external: true
        targetPort: 8080
        transport: 'auto'
        allowInsecure: false
      }
      secrets: [
        {
          name: 'mssql-password'
          value: sqlAdminPassword
        }
      ]
    }
    template: {
      containers: [
        {
          name: appName
          image: containerImage
          resources: {
            cpu: json('0.25')
            memory: '0.5Gi'
          }
          env: [
            {
              name: 'MSSQL_HOST'
              value: sqlServer.properties.fullyQualifiedDomainName
            }
            {
              name: 'MSSQL_PORT'
              value: '1433'
            }
            {
              name: 'MSSQL_DATABASE'
              value: sqlDatabaseName
            }
            {
              name: 'MSSQL_USER'
              value: sqlAdminLogin
            }
            {
              name: 'MSSQL_PASSWORD'
              secretRef: 'mssql-password'
            }
            {
              name: 'MSSQL_ENCRYPT'
              value: 'strict'
            }
            {
              name: 'MSSQL_TRUST_SERVER_CERTIFICATE'
              value: 'false'
            }
            {
              name: 'PORT'
              value: '8080'
            }
            {
              name: 'HOST'
              value: '0.0.0.0'
            }
            {
              name: 'DATA_DIR'
              value: '/app/data'
            }
            {
              name: 'FRONTEND_DIST_DIR'
              value: '/app/frontend/dist'
            }
            {
              name: 'ENABLE_DAILY_SYNC'
              value: 'true'
            }
            {
              name: 'SYNC_INTERVAL_HOURS'
              value: '24'
            }
            {
              name: 'RUST_LOG'
              value: 'info,mssql_tds=warn'
            }
            {
              name: 'CF_WEB_ANALYTICS_TOKEN'
              value: cfWebAnalyticsToken
            }
          ]
          probes: enableHealthProbes ? [
            {
              type: 'Startup'
              httpGet: {
                path: '/api/health'
                port: 8080
              }
              initialDelaySeconds: 10
              periodSeconds: 10
              timeoutSeconds: 5
              failureThreshold: 30
            }
            {
              type: 'Readiness'
              httpGet: {
                path: '/api/health'
                port: 8080
              }
              periodSeconds: 15
              timeoutSeconds: 5
              failureThreshold: 3
            }
            {
              type: 'Liveness'
              httpGet: {
                path: '/api/health'
                port: 8080
              }
              periodSeconds: 30
              timeoutSeconds: 5
              failureThreshold: 3
            }
          ] : []
        }
      ]
      scale: {
        // Keep maxReplicas = 1 while daily sync runs in-process to prevent concurrent sync races & stale caches
        minReplicas: 1
        maxReplicas: 1
      }
    }
  }
}

output containerAppFqdn string = containerApp.properties.configuration.ingress.fqdn
output containerAppUrl string = 'https://${containerApp.properties.configuration.ingress.fqdn}'
output sqlServerFqdn string = sqlServer.properties.fullyQualifiedDomainName
output sqlDatabaseName string = sqlDatabase.name
