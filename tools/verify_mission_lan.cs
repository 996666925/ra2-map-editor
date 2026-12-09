#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
#:include lib/LanChecks.cs
return V.Guard(() => LanChecks.Run(args, V.Self()));
