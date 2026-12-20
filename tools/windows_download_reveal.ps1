# A reveal is a desktop activation request; exercise genuine user input.
function Click-Download-Reveal([string]$ButtonName = 'Show in folder') {
  Activate-Tauridium
  $Click=@{ Point=$null }
  Wait-For {
    $Button=Find-Control $ButtonName ([Windows.Automation.ControlType]::Button)
    if (-not $Button -or $Button.Current.IsOffscreen -or -not $Button.Current.IsEnabled) { return $false }
    $Bounds=$Button.Current.BoundingRectangle
    if ($Bounds.IsEmpty -or $Bounds.Width -le 0 -or $Bounds.Height -le 0) { return $false }
    foreach ($Value in @($Bounds.Left,$Bounds.Top,$Bounds.Width,$Bounds.Height)) {
      if ([Double]::IsNaN($Value) -or [Double]::IsInfinity($Value)) { return $false }
    }
    $Point=New-Object ChromeNative+Point
    $Point.X=[int]($Bounds.Left+$Bounds.Width/2); $Point.Y=[int]($Bounds.Top+$Bounds.Height/2)
    if (-not [ChromeNative]::OwnsPoint($script:Window,$Point)) { return $false }
    $Click.Point=$Point
    return $true
  } 'uncovered native download reveal button'
  [ChromeNative]::ClickPoint($script:Window,$Click.Point.X,$Click.Point.Y,$false)
}

function Open-Recent-Downloads([switch]$FromSidebar) {
  Activate-Tauridium
  if ($FromSidebar) {
    Invoke-Control 'Recent downloads'
  } else {
    Check ($null -eq (Find-Control 'Recent downloads' ([Windows.Automation.ControlType]::Button))) 'Navigate placement leaves the sidebar without a Downloads button'
    Invoke-Control 'Navigate' ([Windows.Automation.ControlType]::MenuItem)
    try {
      Wait-For { [ChromeNative]::ClickPopupItem($script:Window,'Downloads') } 'enabled Downloads item in the native Navigate menu'
      Wait-For { -not [ChromeNative]::HasPopup($script:Child.Id) } 'dismissed native Navigate menu'
    } finally {
      if ([ChromeNative]::HasPopup($script:Child.Id)) {
        # Cancel menu tracking so the failure does not block the fixture close.
        [ChromeNative]::PostMessageW($script:Window,0x1f,[IntPtr]::Zero,[IntPtr]::Zero) | Out-Null
      }
    }
  }
  Wait-For { $null -ne (Find-Control 'Close recent downloads' ([Windows.Automation.ControlType]::Button)) } 'recent downloads panel'
}

function Set-Downloads-Sidebar([bool]$Enabled) {
  Open-Advanced
  $SettingName='Show Downloads in sidebar'
  $CheckBox=[Windows.Automation.ControlType]::CheckBox
  $Pattern=[Windows.Automation.TogglePattern]::Pattern
  $Before=if ($Enabled) { [Windows.Automation.ToggleState]::Off } else { [Windows.Automation.ToggleState]::On }
  Wait-For {
    $Control=Find-Control $SettingName $CheckBox
    $Control -and $Control.Current.IsEnabled -and $Control.GetCurrentPattern($Pattern).Current.ToggleState -eq $Before
  } 'current Downloads sidebar setting in Advanced'
  # Use the checkbox's scoped accessibility action. WebView2 can expose
  # DOM focus before routing keyboard input to the Settings controller.
  (Find-Control $SettingName $CheckBox).GetCurrentPattern($Pattern).Toggle()
  Wait-For {
    $Choice=(Read-Settings).PSObject.Properties['showDownloadsInSidebar']
    $Choice -and $Choice.Value -eq $Enabled
  } 'saved Downloads sidebar choice'
  Wait-For {
    ($null -ne (Find-Control 'Recent downloads' ([Windows.Automation.ControlType]::Button))) -eq $Enabled
  } 'live Downloads button placement'
}

function Set-Download-Retention([bool]$Enabled) {
  $Name='Keep recent downloads between sessions'
  $Type=[Windows.Automation.ControlType]::CheckBox
  $Pattern=[Windows.Automation.TogglePattern]::Pattern
  $Expected=if ($Enabled) { [Windows.Automation.ToggleState]::On } else { [Windows.Automation.ToggleState]::Off }
  Wait-For { $null -ne (Find-Control $Name $Type) } 'download retention checkbox'
  $State=(Find-Control $Name $Type).GetCurrentPattern($Pattern)
  if ($State.Current.ToggleState -ne $Expected) { $State.Toggle() }
  Wait-For { (Find-Control $Name $Type).GetCurrentPattern($Pattern).Current.ToggleState -eq $Expected } 'saved download retention choice'
}

# Called only by the fresh-host Windows GUI gate; uses synthetic files only.
function Test-Download-Reveal {
  $Fixture=Join-Path $Output 'synthetic-download'
  [IO.Directory]::CreateDirectory($Fixture) | Out-Null
  $Destination=Join-Path $Output ('tauridium-download-'+[Guid]::NewGuid().ToString('N'))
  [IO.Directory]::CreateDirectory($Destination) | Out-Null
  $Filename='download, % example.txt'
  $Expected=Join-Path $Destination $Filename
  $Payload='synthetic download contents'
  [IO.File]::WriteAllText((Join-Path $Fixture 'payload.bin'),$Payload,$Utf8)
  [IO.File]::WriteAllText((Join-Path $Fixture 'fixture.html'),
    ('<!doctype html><meta charset="utf-8"><h1>Download selection fixture</h1><a href="/payload.bin" download="'+$Filename+'">Download selection fixture file</a>'),$Utf8)
  $Server=Start-HttpFixtureServer -Python (Get-Command python.exe -ErrorAction Stop).Source -Directory $Fixture
  $Explorer=$null
  $Shell=$null
  try {
    Wait-HttpFixtureServer $Server -Seconds 30
    $Port=$Server.Port
    $Services=@(@{id='download-fixture';name='Download fixture';recipeId='custom-website';isEnabled=$true;isLocalRecipe=$true;order=0;customUrl="http://127.0.0.1:$Port/fixture.html"})
    [IO.File]::WriteAllText((Join-Path $ProfileRoot 'local_profile.json'),(@{version=1;services=$Services;workspaces=@()} | ConvertTo-Json -Depth 6),$Utf8)
    $Config=Read-Settings
    foreach ($Entry in @{
      downloadToasts=$true; downloadToastDuration=0; downloadToastLocation='none';
      askEachDownload=$false; downloadDirectory=$Destination; preloadServices=$false;
      fetchMissingServiceIcons=$false; closeToSystemTray=$false
    }.GetEnumerator()) { $Config | Add-Member -NotePropertyName $Entry.Key -NotePropertyValue $Entry.Value -Force }
    [IO.File]::WriteAllText($Settings,($Config | ConvertTo-Json -Depth 12),$Utf8)
    Start-Tauridium
    Invoke-Control 'Download selection fixture file' ([Windows.Automation.ControlType]::Hyperlink)
    Wait-For { Test-Path -LiteralPath $Expected -PathType Leaf } 'actual native completed download'
    Check ([IO.File]::ReadAllText($Expected) -ceq $Payload) 'download payload is complete'
    # Keep the intended download between decoys for name, size and date sorts.
    # Opening a folder or selecting its first item cannot satisfy this check.
    $Older=Join-Path $Destination '000-unselected.txt'
    $Newer=Join-Path $Destination 'zzz-unselected.txt'
    [IO.File]::WriteAllText($Older,'0',$Utf8)
    [IO.File]::WriteAllText($Newer,('x'*4096),$Utf8)
    $SavedAt=[IO.File]::GetLastWriteTimeUtc($Expected)
    [IO.File]::SetLastWriteTimeUtc($Older,$SavedAt.AddHours(-1))
    [IO.File]::SetLastWriteTimeUtc($Newer,$SavedAt.AddHours(1))
    Click-Download-Reveal
    $FolderName=[IO.Path]::GetFileName($Destination)
    $ClassCondition=New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::ClassNameProperty,'CabinetWClass')
    $Owned=@{ Window=$null }
    Wait-For {
      $FolderWindows=@([Windows.Automation.AutomationElement]::RootElement.FindAll([Windows.Automation.TreeScope]::Children,$ClassCondition) |
        Where-Object { $_.Current.Name.IndexOf($FolderName,[StringComparison]::Ordinal) -ge 0 })
      if ($FolderWindows.Count -gt 1) { throw 'Ambiguous fixture Explorer window.' }
      if ($FolderWindows.Count -eq 1) { $Owned.Window=$FolderWindows[0]; return $true }
      return $false
    } 'fixture-owned Explorer folder window'
    $Handle=[long]$Owned.Window.Current.NativeWindowHandle
    # Make the owned file-manager view observable without selecting any item.
    [ChromeNative]::ShowWindow([IntPtr]$Handle,9) | Out-Null
    [ChromeNative]::SetForegroundWindow([IntPtr]$Handle) | Out-Null
    Wait-For { [ChromeNative]::GetForegroundWindow() -eq [IntPtr]$Handle } 'foreground fixture Explorer window'
    $Shell=New-Object -ComObject Shell.Application
    # Windows 11 can expose several tab documents for one Explorer HWND.
    # Bind the synthetic folder document as well as its window before reading
    # its selection. Windows filesystem paths compare without case sensitivity.
    $Selection=@{ Explorer=$null; Documents=0; FolderMatches=0; Count=-1; ExactCase=$false }
    try {
      Wait-For {
        $Selection.Documents=0; $Selection.FolderMatches=0; $Selection.Count=-1
        foreach ($Candidate in $Shell.Windows()) {
          if ([long]$Candidate.HWND -ne $Handle) { continue }
          $Selection.Documents++
          $Document=$Candidate.Document
          if ($null -eq $Document -or $null -eq $Document.Folder) { continue }
          if (-not [string]::Equals([string]$Document.Folder.Self.Path,$Destination,[StringComparison]::OrdinalIgnoreCase)) { continue }
          $Selection.FolderMatches++
          $Selection.Explorer=$Candidate
          $Selected=$Document.SelectedItems()
          $Selection.Count=$Selected.Count
          if ($Selected.Count -ne 1) { continue }
          $SelectedPath=[string]$Selected.Item(0).Path
          $Selection.ExactCase=[string]::Equals($SelectedPath,$Expected,[StringComparison]::Ordinal)
          if ([string]::Equals($SelectedPath,$Expected,[StringComparison]::OrdinalIgnoreCase)) { return $true }
        }
        return $false
      } 'exact completed download selected in its parent'
    } finally {
      # Read-only UIA cross-check if legacy Shell automation reports no selection.
      # Restrict lookup to our unique fixture window and known synthetic filename.
      $AccessibleSelected=$false
      $AccessibleStatus='available'
      try {
        $FullName=New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::NameProperty,$Filename)
        $ShortName=New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::NameProperty,([IO.Path]::GetFileNameWithoutExtension($Filename)))
        $KnownName=New-Object Windows.Automation.OrCondition($FullName,$ShortName)
        foreach ($Node in $Owned.Window.FindAll([Windows.Automation.TreeScope]::Descendants,$KnownName)) {
          $Item=$Node
          for ($Depth=0; $Depth -lt 5 -and $null -ne $Item; $Depth++) {
            $Pattern=$null
            if ($Item.TryGetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern,[ref]$Pattern)) {
              if ($Pattern.Current.IsSelected -and -not $Item.Current.IsOffscreen) { $AccessibleSelected=$true }
              break
            }
            $Item=[Windows.Automation.TreeWalker]::ControlViewWalker.GetParent($Item)
          }
        }
      } catch [Windows.Automation.ElementNotAvailableException] { $AccessibleStatus='unavailable' }
      Write-Host ('Fixture accessibility metadata: knownFileSelected={0}; status={1}; foreground={2}' -f $AccessibleSelected,$AccessibleStatus,([ChromeNative]::GetForegroundWindow() -eq [IntPtr]$Handle))
      Write-Host ('Fixture selection metadata: documents={0}; matchingFolders={1}; selectedCount={2}; exactPathCase={3}' -f $Selection.Documents,$Selection.FolderMatches,$Selection.Count,$Selection.ExactCase)
      $Explorer=$Selection.Explorer
    }
    Check ($null -ne $Explorer) 'fixture Explorer HWND and document match the opened folder'
    Check ([string]::Equals([string]$Explorer.Document.Folder.Self.Path,$Destination,[StringComparison]::OrdinalIgnoreCase)) 'Show in folder opens the parent directory'
    Check ([IO.File]::ReadAllText($Expected) -ceq $Payload) 'Show in folder preserves the downloaded file'
    $Explorer.Quit(); $Explorer=$null
    Activate-Tauridium
    Wait-For { $null -ne (Find-Control 'File shown in folder.') } 'reveal acknowledgement without dismissing the notification'
    $Moved=Join-Path $Destination 'moved.txt'
    Move-Item -LiteralPath $Expected -Destination $Moved
    Click-Download-Reveal
    Wait-For { $null -ne (Find-Control 'This download is no longer at its saved location. It may have been moved or deleted.') } 'moved-file explanation'
    Check ($null -ne (Find-Control 'Show in folder')) 'moved-file failure retains the retry action'
    Invoke-Control 'Dismiss download notification'
    Wait-For {
      # Closing the toast removes its WebView from the live automation tree.
      # Require the service document and retry a stale element during teardown.
      try {
        ($null -ne (Find-Control 'Download selection fixture file' ([Windows.Automation.ControlType]::Hyperlink))) -and
          ($null -eq (Find-Control 'Show in folder'))
      } catch [Windows.Automation.ElementNotAvailableException] { $false }
    } 'dismissed download action with the service still open'
    Check $true 'completed downloads reveal safely and moved files remain dismissible'

    Open-Recent-Downloads
    $HistoryButton="Show in folder: $Filename"
    Click-Download-Reveal $HistoryButton
    Wait-For { $null -ne (Find-Control 'This download is no longer at its saved location. It may have been moved or deleted.') } 'moved file feedback from recent downloads'
    Invoke-Control 'Clear list'
    Wait-For { $null -ne (Find-Control 'No recent downloads.') } 'cleared recent download list'
    Check ([IO.File]::ReadAllText($Moved) -ceq $Payload) 'clearing recent downloads preserves files'
    Set-Downloads-Sidebar $true
    Stop-Tauridium

    $Config=Read-Settings
    $Config.downloadToasts=$false
    [IO.File]::WriteAllText($Settings,($Config | ConvertTo-Json -Depth 12),$Utf8)
    Start-Tauridium
    Wait-For { $null -ne (Find-Control 'Download selection fixture file' ([Windows.Automation.ControlType]::Hyperlink)) } 'ready download fixture after restart'
    Open-Recent-Downloads -FromSidebar
    Wait-For { $null -ne (Find-Control 'No recent downloads.') } 'recent downloads are empty after restart'
    Invoke-Control 'Close recent downloads'
    Invoke-Control 'Download selection fixture file' ([Windows.Automation.ControlType]::Hyperlink)
    Wait-For { Test-Path -LiteralPath $Expected -PathType Leaf } 'real download with completion toasts disabled'
    Open-Recent-Downloads -FromSidebar
    Wait-For { $null -ne (Find-Control $HistoryButton ([Windows.Automation.ControlType]::Button)) } 'recent download is listed with completion toasts disabled'
    Check ($null -eq (Find-Control 'Dismiss download notification')) 'recent downloads do not enable completion toasts'
    $HistoryFile=Join-Path $ProfileRoot 'recent-downloads-local.json'
    Check (-not (Test-Path -LiteralPath $HistoryFile)) 'default download history is session-only'
    Set-Download-Retention $true
    Wait-For { Test-Path -LiteralPath $HistoryFile -PathType Leaf } 'private history after opting in'
    Stop-Tauridium

    Start-Tauridium
    Open-Recent-Downloads -FromSidebar
    Wait-For { $null -ne (Find-Control 'Earlier sessions (1)') } 'earlier download group after restart'
    $EarlierButton=Find-Control $HistoryButton ([Windows.Automation.ControlType]::Button)
    Check ($null -eq $EarlierButton -or $EarlierButton.Current.IsOffscreen) 'older downloads are collapsed on opening the list'
    Invoke-Control 'Earlier sessions (1)'
    Wait-For {
      $EarlierButton=Find-Control $HistoryButton ([Windows.Automation.ControlType]::Button)
      $EarlierButton -and -not $EarlierButton.Current.IsOffscreen
    } 'restored folder action for the earlier download'
    Set-Download-Retention $false
    Wait-For { $null -ne (Find-Control 'No recent downloads.') } 'earlier download erased after opting out'
    Check (-not (Test-Path -LiteralPath $HistoryFile)) 'opting out removes the saved history'
    Check ([IO.File]::ReadAllText($Expected) -ceq $Payload) 'opting out preserves files'
    Set-Downloads-Sidebar $false
    Open-Recent-Downloads
    Check $true 'Downloads returns to Navigate immediately after disabling the sidebar button'
    Stop-Tauridium
  } finally {
    try {
      if ($null -ne $Explorer) { $Explorer.Quit() }
      if ($script:Child -and -not $script:Child.HasExited) { Stop-Tauridium }
    } finally {
      if ($null -ne $Shell) { [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($Shell) }
      Stop-HttpFixtureServer $Server
    }
  }
}
