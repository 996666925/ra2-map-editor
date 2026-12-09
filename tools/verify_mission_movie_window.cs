#!/usr/bin/env dotnet
#:property TargetFramework=net10.0-windows
#:property UseWindowsForms=true
#:property PublishAot=false
#:include lib/Verification.cs
#:include lib/Desktop.cs
#:include lib/MediaWindow.cs
return V.Guard(() => MediaWindow.RunPair(args, V.Self()));
