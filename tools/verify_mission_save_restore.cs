#!/usr/bin/env dotnet
#:property TargetFramework=net10.0
#:property PublishAot=false
#:include lib/Verification.cs
#:include lib/SaveRestore.cs
return V.Guard(() => SaveRestore.Run(args, V.Self()));
