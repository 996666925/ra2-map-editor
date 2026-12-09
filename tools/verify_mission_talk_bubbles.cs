#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
#:include lib/GpuChecks.cs
return V.Guard(() => GpuChecks.Run("talk_bubbles", args, V.Self()));
