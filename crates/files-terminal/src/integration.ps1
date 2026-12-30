# Files' shell integration (DESIGN 7.8). Files reads this script out of shared memory
# into the shell after the person's own profile; it lives only in this session and
# writes nothing to disk or to any profile. It tells Files where the shell is through
# marks that carry the session's token, and gives Files two hidden chords no keyboard
# has: Ctrl+Alt+Shift+F23 runs a line (only when nothing is typed), and
# Ctrl+Alt+Shift+F24 goes to a folder, keeping the typed line.
# Windows PowerShell 5.1 and PowerShell 7 both run it, so it stays within what 5.1 has.

$null = New-Module -Name FilesTerminal -ArgumentList @(
    $env:FILES_TERMINAL, $env:FILES_TERMINAL_TOKEN, $env:FILES_TERMINAL_HISTORY
) -ScriptBlock {
    param([string]$MapName, [string]$Token, [string]$History)

    # Programs started from here never see them, so none can write a mark of its own.
    foreach ($name in 'FILES_TERMINAL', 'FILES_TERMINAL_TOKEN', 'FILES_TERMINAL_HISTORY') {
        [Environment]::SetEnvironmentVariable($name, $null, 'Process')
    }
    # Folder names with emoji survive PSReadLine's redraws.
    [Console]::OutputEncoding = [Text.Encoding]::UTF8

    $script:Esc = [string][char]27
    $script:LastEpoch = [uint32]0

    function Send-Mark([string]$Kind, [string[]]$Fields = @()) {
        $text = $script:Esc + ']7766;' + $Token + ';' + $Kind
        foreach ($field in $Fields) {
            $text += ';' + [Uri]::EscapeDataString([string]$field)
        }
        [Console]::Write($text + $script:Esc + '\')
    }

    # Files' text for the chord just pressed. The epoch reads 4294967295 while Files
    # writes; read it before and after the text, and take the text only when both agree
    # and it wasn't taken before.
    function Read-Payload {
        try {
            $map = [IO.MemoryMappedFiles.MemoryMappedFile]::OpenExisting($MapName)
        } catch {
            return $null
        }
        try {
            $view = $map.CreateViewAccessor()
            try {
                $before = $view.ReadUInt32(@@EPOCH_AT@@)
                if ($before -eq [uint32]::MaxValue -or $before -eq $script:LastEpoch) {
                    return $null
                }
                $length = $view.ReadUInt32(@@PAYLOAD_LEN_AT@@)
                if ($length -gt @@PAYLOAD_MAX@@) {
                    return $null
                }
                $bytes = New-Object byte[] $length
                if ($length -gt 0) {
                    $stream = $map.CreateViewStream(@@PAYLOAD_AT@@, $length)
                    try {
                        [void]$stream.Read($bytes, 0, $length)
                    } finally {
                        $stream.Dispose()
                    }
                }
                if ($view.ReadUInt32(@@EPOCH_AT@@) -ne $before) {
                    return $null
                }
                $script:LastEpoch = $before
                return [Text.Encoding]::UTF8.GetString($bytes)
            } finally {
                $view.Dispose()
            }
        } finally {
            $map.Dispose()
        }
    }

    # Each prompt says where the shell is, then the person's own prompt draws.
    $script:OwnPrompt = $function:prompt
    function global:prompt {
        $here = Get-Location
        if ($here.Provider.Name -eq 'FileSystem') {
            Send-Mark 'where' @('fs', $here.ProviderPath)
        } else {
            Send-Mark 'where' @('other', $here.Path)
        }
        Send-Mark 'prompt'
        if ($null -ne $script:OwnPrompt) {
            & $script:OwnPrompt
        } else {
            'PS ' + $here.Path + '> '
        }
    }

    $readline = $null -ne (Get-Module PSReadLine)
    if ($readline) {
        switch ($History) {
            'off' { Set-PSReadLineOption -HistorySaveStyle SaveNothing }
            'person' { }
            default {
                if ($History -ne '') { Set-PSReadLineOption -HistorySavePath $History }
            }
        }

        # A line accepted: a command runs, and Files waits for the next prompt.
        $script:OwnAddToHistory = (Get-PSReadLineOption).AddToHistoryHandler
        Set-PSReadLineOption -AddToHistoryHandler {
            param([string]$line)
            Send-Mark 'run'
            if ($null -ne $script:OwnAddToHistory) {
                return $script:OwnAddToHistory.Invoke($line)
            }
            return $true
        }

        Set-PSReadLineKeyHandler -Chord 'Ctrl+Alt+Shift+F23' -BriefDescription 'FilesRunLine' -ScriptBlock {
            $text = Read-Payload
            if ($null -eq $text) {
                Send-Mark 'none'
                return
            }
            $line = $null
            $cursor = $null
            [Microsoft.PowerShell.PSConsoleReadLine]::GetBufferState([ref]$line, [ref]$cursor)
            if ($line.Length -gt 0) {
                Send-Mark 'refused' @($text)
                return
            }
            [Microsoft.PowerShell.PSConsoleReadLine]::Insert($text)
            Send-Mark 'ran' @($text)
            [Microsoft.PowerShell.PSConsoleReadLine]::AcceptLine()
        }

        Set-PSReadLineKeyHandler -Chord 'Ctrl+Alt+Shift+F24' -BriefDescription 'FilesGoTo' -ScriptBlock {
            $folder = Read-Payload
            if ($null -eq $folder) {
                Send-Mark 'none'
                return
            }
            try {
                Set-Location -LiteralPath $folder -ErrorAction Stop
            } catch {
                Send-Mark 'goerr' @($folder, $_.Exception.Message)
                return
            }
            Send-Mark 'went' @((Get-Location).ProviderPath)
            $line = $null
            $cursor = $null
            [Microsoft.PowerShell.PSConsoleReadLine]::GetBufferState([ref]$line, [ref]$cursor)
            Send-Mark 'line' @($line, [string]$cursor)
            [Microsoft.PowerShell.PSConsoleReadLine]::InvokePrompt()
        }
    }

    Send-Mark 'ready' @($(if ($readline) { '1' } else { '0' }))
    Export-ModuleMember -Function @()
} | Import-Module -Global
