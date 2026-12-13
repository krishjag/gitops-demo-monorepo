targetScope = 'resourceGroup'

param appName string
param desiredVersion string = 'v2'

resource environment 'Microsoft.App/managedEnvironments@2025-01-01' existing = {
  name: 'cae-riatix-innov'
}

resource probe 'Microsoft.App/containerApps@2025-01-01' = {
  name: appName
  location: 'eastus2'
  tags: {
    experiment: 'gitops-assessment'
    desiredVersion: desiredVersion
  }
  properties: {
    environmentId: environment.id
    workloadProfileName: 'Consumption'
    configuration: {
      activeRevisionsMode: 'Single'
      ingress: {
        external: false
        targetPort: 8080
        transport: 'auto'
        allowInsecure: false
      }
    }
    template: {
      containers: [
        {
          name: 'app'
          image: 'public.ecr.aws/docker/library/node@sha256:ffa7e4953a77541cb9a9fc153ef4a55087b4d2c6af82fe8395b95beff5465f91'
          command: [
            'node'
            '-e'
            'require("node:http").createServer((q,s)=>{s.setHeader("content-type","application/json");s.end(JSON.stringify({version:process.env.APP_VERSION,synthetic:true}))}).listen(8080,"0.0.0.0")'
          ]
          env: [
            {
              name: 'APP_VERSION'
              value: desiredVersion
            }
          ]
          resources: {
            cpu: json('0.25')
            memory: '0.5Gi'
          }
          probes: [
            {
              type: 'Readiness'
              httpGet: {
                path: '/'
                port: 8080
              }
              periodSeconds: 5
            }
          ]
        }
      ]
      scale: {
        minReplicas: 1
        maxReplicas: 1
      }
    }
  }
}

