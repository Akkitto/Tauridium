# Account-free HTTP fixtures must never create a console or steal GUI-test focus.
function Start-HttpFixtureServer {
  param(
    [Parameter(Mandatory = $true)][string]$Python,
    [Parameter(Mandatory = $true)][string]$Directory,
    [ValidateRange(0,65535)][int]$Port = 0
  )
  $Directory = (Resolve-Path -LiteralPath $Directory).Path
  $Info = New-Object Diagnostics.ProcessStartInfo
  $Info.FileName = $Python
  $FixtureScript = Join-Path $PSScriptRoot 'windows_fixture_server.py'
  $Info.Arguments = '-I -u "{0}" {1}' -f $FixtureScript,$Port
  $Info.WorkingDirectory = $Directory
  $Info.UseShellExecute = $false
  $Info.CreateNoWindow = $true
  $Info.RedirectStandardOutput = $true
  $Info.RedirectStandardError = $true
  $Process = New-Object Diagnostics.Process
  $Process.StartInfo = $Info
  $Started = $false
  try {
    if (-not $Process.Start()) { throw 'Unable to start the HTTP fixture server.' }
    $Started = $true
    # The first stdout line is sent only after the child owns a listening socket.
    # Drain stderr immediately so network request logs cannot block the server.
    return [PSCustomObject]@{
      Process = $Process
      Ready = $Process.StandardOutput.ReadLineAsync()
      Stderr = $Process.StandardError.ReadToEndAsync()
      Directory = $Directory
      RequestedPort = $Port
      Port = 0
      Stopped = $false
    }
  } catch {
    try {
      if ($Started -and -not $Process.HasExited) {
        $Process.Kill()
        if (-not $Process.WaitForExit(5000)) { throw 'HTTP fixture server did not stop after startup failed.' }
      }
    } finally { $Process.Dispose() }
    throw
  }
}

function Wait-HttpFixtureServer {
  param([Parameter(Mandatory = $true)]$Server, [ValidateRange(1,45)][int]$Seconds = 15)
  $Deadline = [DateTime]::UtcNow.AddSeconds($Seconds)
  $LastConnectionError = 'no response'
  do {
    if ($Server.Process.HasExited) {
      throw "HTTP fixture server exited with code $($Server.Process.ExitCode) before becoming ready."
    }
    if ($Server.Port -eq 0) {
      if (-not $Server.Ready.IsCompleted) {
        Start-Sleep -Milliseconds 100
        continue
      }
      $AnnouncedPort = $Server.Ready.GetAwaiter().GetResult()
      if ($null -eq $AnnouncedPort -and $Server.Process.WaitForExit(1000)) {
        throw "HTTP fixture server exited with code $($Server.Process.ExitCode) before becoming ready."
      }
      $Port = 0
      if (-not [int]::TryParse($AnnouncedPort, [ref]$Port) -or
          $Port -lt 1 -or $Port -gt 65535 -or ($Server.RequestedPort -ne 0 -and $Port -ne $Server.RequestedPort)) {
        throw 'HTTP fixture server did not announce a valid listening port.'
      }
      $Server.Port = $Port
    }
    # This fixture is bound to an IPv4 loopback address. Bypass runner proxy
    # discovery for this request only, including under Windows PowerShell 5.1.
    $Request = [Net.HttpWebRequest][Net.WebRequest]::Create("http://127.0.0.1:$($Server.Port)/fixture.html")
    $Request.Proxy = $null
    $Request.KeepAlive = $false
    $Request.AllowAutoRedirect = $false
    $Request.Timeout = 2000
    try {
      $Response = $Request.GetResponse()
      try {
        if ($Response.StatusCode -eq [Net.HttpStatusCode]::OK) { return }
        throw "Unexpected HTTP fixture status: $([int]$Response.StatusCode)."
      } finally { $Response.Dispose() }
    } catch [Net.WebException] {
      $ErrorResponse = $_.Exception.Response
      if ($ErrorResponse) { $ErrorResponse.Dispose() }
      if ($_.Exception.Status -notin @('ConnectFailure','Timeout','ReceiveFailure')) { throw }
      $LastConnectionError = $_.Exception.Status
    }
    Start-Sleep -Milliseconds 100
  } while ([DateTime]::UtcNow -lt $Deadline)
  if ($Server.Process.HasExited) {
    throw "HTTP fixture server exited with code $($Server.Process.ExitCode) before becoming ready."
  }
  if ($Server.Port -eq 0) { throw 'Timed out waiting for the HTTP fixture to announce a listening port.' }
  throw "Timed out waiting for the local HTTP fixture server on port $($Server.Port) ($LastConnectionError)."
}

function Stop-HttpFixtureServer {
  param([Parameter(Mandatory = $true)]$Server)
  if ($Server.Stopped) { return }
  try {
    if (-not $Server.Process.HasExited) {
      $Server.Process.Kill()
      if (-not $Server.Process.WaitForExit(5000)) { throw 'HTTP fixture server did not stop.' }
    }
    $Tasks = [Threading.Tasks.Task[]]@($Server.Ready, $Server.Stderr)
    if (-not [Threading.Tasks.Task]::WaitAll($Tasks,5000)) { throw 'HTTP fixture server output did not close.' }
    $Encoding = New-Object Text.UTF8Encoding($false)
    [IO.File]::WriteAllText((Join-Path $Server.Directory 'server.log'),$Server.Ready.GetAwaiter().GetResult(),$Encoding)
    [IO.File]::WriteAllText((Join-Path $Server.Directory 'server-errors.log'),$Server.Stderr.GetAwaiter().GetResult(),$Encoding)
  } finally {
    $Server.Process.Dispose()
    $Server.Stopped = $true
  }
}
