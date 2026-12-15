# Starts PostgreSQL and RabbitMQ in Docker, builds the bench and runs every test.
# From this folder:
#   ./run.ps1                       every test, against the NuGet packages of CAP 10.1.0
#   ./run.ps1 <test>                one test
#   ./run.ps1 all <CAP checkout>    against CAP built from that source (e.g. a clone of master)
param([string]$Test = "all", [string]$CapSource = "")
$ErrorActionPreference = "Stop"
docker rm -f keel-cap-pg keel-cap-rmq 2>$null | Out-Null
docker run -d --name keel-cap-pg -e POSTGRES_PASSWORD=bench -p 55432:5432 postgres:16-alpine | Out-Null
docker run -d --name keel-cap-rmq -p 55672:5672 rabbitmq:4-management | Out-Null
dotnet build -c Release --nologo -v q cap-8.3.2/Cap832.csproj
if ($CapSource) {
    dotnet build -c Release --nologo -v q "-p:CapSource=$CapSource" -o bin/cap-source
    dotnet bin/cap-source/Bench.dll $Test
} else {
    dotnet build -c Release --nologo -v q
    dotnet bin/Release/net10.0/Bench.dll $Test
}
