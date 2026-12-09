#!/usr/bin/env dotnet
#:property TargetFramework=net10.0-windows
#:property UseWindowsForms=true
#:property PublishAot=false
#:package NAudio@2.2.1
#:package MathNet.Numerics@5.0.0
#:include lib/Verification.cs
#:include lib/Desktop.cs
#:include lib/Audio.cs
#:include lib/MediaWindow.cs
#:include lib/MediaChecks.cs
return V.Guard(() => MediaChecks.Run("radar_media", args, V.Self()));
