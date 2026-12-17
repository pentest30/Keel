# Starts PostgreSQL and RabbitMQ in Docker, builds the bench and runs every test.
# From this folder:
#   ./run.ps1                          every test, against the NuGet packages of Brighter 10.8.2
#   ./run.ps1 <test>                   one test
#   ./run.ps1 <test> <Brighter checkout>
#                                      against Brighter built from that source (e.g. master);
#                                      master needs Microsoft.Extensions.Hosting 10.0.16
param([string]$Test = "all", [string]$BrighterSource = "", [string]$HostingVersion = "")
$ErrorActionPreference = "Stop"
docker rm -f keel-br-pg keel-br-rmq 2>$null | Out-Null
docker run -d --name keel-br-pg -e POSTGRES_PASSWORD=bench -p 55434:5432 postgres:16-alpine | Out-Null
docker run -d --name keel-br-rmq -p 55674:5672 rabbitmq:4-management | Out-Null
if ($BrighterSource -eq "") {
    dotnet build -c Release --nologo -v q
} else {
    if ($HostingVersion -eq "") { $HostingVersion = "10.0.16" }
    dotnet build -c Release --nologo -v q -p:BrighterSource=$BrighterSource -p:HostingVersion=$HostingVersion
}
dotnet bin/Release/net10.0/Bench.dll $Test
