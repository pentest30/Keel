# Starts PostgreSQL and RabbitMQ in Docker, builds the bench and runs every test.
# From this folder:  ./run.ps1            (or ./run.ps1 <test-name>)
param([string]$Test = "all")
$ErrorActionPreference = "Stop"
docker rm -f keel-cap-pg keel-cap-rmq 2>$null | Out-Null
docker run -d --name keel-cap-pg -e POSTGRES_PASSWORD=bench -p 55432:5432 postgres:16-alpine | Out-Null
docker run -d --name keel-cap-rmq -p 55672:5672 rabbitmq:4-management | Out-Null
dotnet build -c Release --nologo -v q
dotnet bin/Release/net10.0/Bench.dll $Test
