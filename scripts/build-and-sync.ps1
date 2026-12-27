<#
.SYNOPSIS
    Compila o servidor Rust (kdenlive-mcp.exe), executa testes, sincroniza o plugin instalado do Antigravity e opcionalmente configura o EffectCraft ou a suíte ArtCraft / CraftSuite no mcp_config.json.
.DESCRIPTION
    1. Localiza cargo.exe (PATH ou %USERPROFILE%\.cargo\bin).
    2. Valida consistência ESTRITA de versão entre server-rs/Cargo.toml e plugin.json (falha em caso de divergência).
    3. Executa `cargo test` (salvo -SkipTests) e `cargo build --release`.
    4. Atualiza `bin/kdenlive-mcp.exe` no repositório e limpa backups `.old` desbloqueados (incluindo `kdenlive-mcp.exe.old`).
    5. Espelha `bin/`, `assets/` (incluindo `assets/motion/*.ecproj`, `*.ectemplate` e `catalog.json`), `skills/` (incluindo subpastas modulares como `skills/kdenlive/SKILL.md`, `skills/effectcraft-vfx/SKILL.md`, etc.), `plugin.json`, `README.md` e `LICENSE` para o plugin instalado
       (removendo arquivos obsoletos deletados do repo).
    6. Quando `-ConfigureEffectCraft` ou `-ConfigureCraftSuite` for passado, cria backup `mcp_config.json.bak` e atualiza o `mcp_config.json` do plugin instalado com roots seguros (`<RepoRoot>/edits`, `<UserProfile>/Videos`, `<Temp>` e `-ExtraWriteRoots`, bloqueando a raiz do código-fonte; e `--automation-read-root` incluindo `<UserProfile>`, `-ExtraReadRoots` e bibliotecas habilitadas em `~/.kdenlive-mcp/libraries.json`), preservando servidores de terceiros não relacionados.
       - `-ConfigureEffectCraft`: modo Dual-MCP (`kdenlive` + `effectcraft`).
       - `-ConfigureCraftSuite`: auto-detecta os CLIs da família ArtCraft / CraftSuite (filtrável por `-CraftApps`) ou registra o gateway único `craft-suite` (`craft-ai-mcp`) quando `-UseCraftGateway` é informado (com fallback limpo para apps individuais).
       Sem nenhuma dessas flags, preserva o `mcp_config.json` local do plugin.
#>
[CmdletBinding()]
param(
    [switch]$SkipTests,
    [switch]$NoSync,
    [switch]$BuildUi,
    [switch]$ConfigureEffectCraft,
    [switch]$ConfigureCraftSuite,
    [string[]]$CraftApps = @(),
    [switch]$UseCraftGateway,
    [ValidateSet("auto", "installed", "portable")]
    [string]$PreferMode = "auto",
    [string[]]$ExtraWriteRoots = @(),
    [string[]]$ExtraReadRoots = @(),
    [string]$PluginDir = (Join-Path $env:USERPROFILE ".gemini\config\plugins\kdenlive")
)

$ErrorActionPreference = "Stop"

# Recarrega PATH do registro (User + Machine) para localizar cargo/dlltool mesmo em shells antigos.
$regUserPath = [Environment]::GetEnvironmentVariable("Path", "User")
$regSysPath = [Environment]::GetEnvironmentVariable("Path", "Machine")
if ($regUserPath -or $regSysPath) {
    $env:PATH = "$regUserPath;$regSysPath;$env:PATH"
}

$RepoRoot = Split-Path -Parent $PSScriptRoot
if ($BuildUi) {
    $uiBuild = Join-Path $RepoRoot "ui\build.py"
    if (Test-Path $uiBuild) {
        Write-Host "[UI] Empacotando MCP App single-file (python ui/build.py)..." -ForegroundColor Cyan
        & python $uiBuild
        if ($LASTEXITCODE -ne 0) { throw "Falha ao empacotar assets/ui/timeline.html (ui/build.py)." }
    }
}
$ServerDir = Join-Path $RepoRoot "server-rs"
$RepoBinDir = Join-Path $RepoRoot "bin"
$RepoExe = Join-Path $RepoBinDir "kdenlive-mcp.exe"
$CargoToml = Join-Path $ServerDir "Cargo.toml"
$PluginJson = Join-Path $RepoRoot "plugin.json"

$script:CraftSuiteCatalog = @(
    [ordered]@{ Id = "effectcraft";   Name = "EffectCraft";   Binary = "effectcraft-cli";   EnvVar = "EFFECTCRAFT_CLI";   AppDir = "EffectCraft";   UseGpuFlag = $true  }
    [ordered]@{ Id = "soundcraft";    Name = "SoundCraft";    Binary = "soundcraft-cli";    EnvVar = "SOUNDCRAFT_CLI";    AppDir = "SoundCraft";    UseGpuFlag = $false }
    [ordered]@{ Id = "photocraft";    Name = "PhotoCraft";    Binary = "photocraft-cli";    EnvVar = "PHOTOCRAFT_CLI";    AppDir = "PhotoCraft";    UseGpuFlag = $false }
    [ordered]@{ Id = "vectorcraft";   Name = "VectorCraft";   Binary = "vectorcraft-cli";   EnvVar = "VECTORCRAFT_CLI";   AppDir = "VectorCraft";   UseGpuFlag = $false }
    [ordered]@{ Id = "lightcraft";    Name = "LightCraft";    Binary = "lightcraft-cli";    EnvVar = "LIGHTCRAFT_CLI";    AppDir = "LightCraft";    UseGpuFlag = $false }
    [ordered]@{ Id = "anicraft";      Name = "AniCraft";      Binary = "anicraft-cli";      EnvVar = "ANICRAFT_CLI";      AppDir = "AniCraft";      UseGpuFlag = $false }
    [ordered]@{ Id = "deckcraft";     Name = "DeckCraft";     Binary = "deckcraft-cli";     EnvVar = "DECKCRAFT_CLI";     AppDir = "DeckCraft";     UseGpuFlag = $false }
    [ordered]@{ Id = "designcraft";   Name = "DesignCraft";   Binary = "designcraft-cli";   EnvVar = "DESIGNCRAFT_CLI";   AppDir = "DesignCraft";   UseGpuFlag = $false }
    [ordered]@{ Id = "figcraft";      Name = "FigCraft";      Binary = "figcraft-cli";      EnvVar = "FIGCRAFT_CLI";      AppDir = "FigCraft";      UseGpuFlag = $false }
    [ordered]@{ Id = "materialcraft"; Name = "MaterialCraft"; Binary = "materialcraft-cli"; EnvVar = "MATERIALCRAFT_CLI"; AppDir = "MaterialCraft"; UseGpuFlag = $false }
    [ordered]@{ Id = "texturecraft";  Name = "TextureCraft";  Binary = "texturecraft-cli";  EnvVar = "TEXTURECRAFT_CLI";  AppDir = "TextureCraft";  UseGpuFlag = $false }
    [ordered]@{ Id = "filmcraft";     Name = "FilmCraft";     Binary = "filmcraft-cli";     EnvVar = "FILMCRAFT_CLI";     AppDir = "FilmCraft";     UseGpuFlag = $false }
)

function Resolve-Cargo {
    $cmd = Get-Command cargo -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $defaultCargo = Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"
    if (Test-Path $defaultCargo) { return $defaultCargo }
    throw "cargo.exe não encontrado no PATH nem em '$defaultCargo'. Instale o Rust com: winget install Rustlang.Rustup"
}

function ConvertTo-SlashPath {
    param([Parameter(Mandatory)][string]$Path)
    $full = [System.IO.Path]::GetFullPath($Path)
    $slashed = $full -replace '\\', '/'
    if ($slashed.Length -gt 3) {
        $slashed = $slashed.TrimEnd('/')
    }
    return $slashed
}

function Resolve-CraftCli {
    param(
        [Parameter(Mandatory)]$AppSpec,
        [switch]$Required
    )

    $checked = [System.Collections.Generic.List[string]]::new()
    $binExe = "$($AppSpec.Binary).exe"
    $envVal = [Environment]::GetEnvironmentVariable($AppSpec.EnvVar)

    if (-not [string]::IsNullOrWhiteSpace($envVal)) {
        $checked.Add("$($AppSpec.EnvVar)=$envVal")
        if (Test-Path -Path $envVal -PathType Leaf) {
            return (Resolve-Path $envVal).Path
        }
    }

    foreach ($cmdName in @($binExe, $AppSpec.Binary)) {
        $cmd = Get-Command $cmdName -ErrorAction SilentlyContinue
        if ($cmd -and $cmd.Source -and (Test-Path -Path $cmd.Source -PathType Leaf)) {
            return (Resolve-Path $cmd.Source).Path
        }
    }
    $checked.Add("PATH ($binExe)")

    $installedCandidates = [System.Collections.Generic.List[string]]::new()
    $portableCandidates = [System.Collections.Generic.List[string]]::new()
    if ($env:KDENLIVE_CRAFTSUITE_PORTABLE_DIR) {
        $portableCandidates.Add((Join-Path $env:KDENLIVE_CRAFTSUITE_PORTABLE_DIR "$($AppSpec.AppDir)\$binExe"))
    }
    if ($env:LOCALAPPDATA) {
        $installedCandidates.Add((Join-Path $env:LOCALAPPDATA "Programs\ArtCraft\$($AppSpec.AppDir)\$binExe"))
        $portableCandidates.Add((Join-Path $env:LOCALAPPDATA "ArtCraft-Portable\$($AppSpec.AppDir)\$binExe"))
        $portableCandidates.Add((Join-Path $env:LOCALAPPDATA "$($AppSpec.AppDir)\$binExe"))
    }
    $pfDefault = "C:\Program Files\ArtCraft\$($AppSpec.AppDir)\$binExe"
    $installedCandidates.Add($pfDefault)
    if ($env:ProgramFiles) {
        $pfCandidate = Join-Path $env:ProgramFiles "ArtCraft\$($AppSpec.AppDir)\$binExe"
        if ($installedCandidates -notcontains $pfCandidate) {
            $installedCandidates.Add($pfCandidate)
        }
    }

    $orderedCandidates = if ($PreferMode -eq "portable") {
        @($portableCandidates.ToArray()) + @($installedCandidates.ToArray())
    } else {
        @($installedCandidates.ToArray()) + @($portableCandidates.ToArray())
    }

    foreach ($cand in $orderedCandidates) {
        $checked.Add($cand)
        if (Test-Path -Path $cand -PathType Leaf) {
            return (Resolve-Path $cand).Path
        }
    }

    # Busca fallback em instalações portáteis/subpastas
    if ($env:LOCALAPPDATA) {
        $scanRoots = if ($PreferMode -eq "portable") {
            @(
                (Join-Path $env:LOCALAPPDATA "ArtCraft-Portable\$($AppSpec.AppDir)"),
                (Join-Path $env:LOCALAPPDATA $AppSpec.AppDir),
                (Join-Path $env:LOCALAPPDATA "Programs\ArtCraft\$($AppSpec.AppDir)")
            )
        } else {
            @(
                (Join-Path $env:LOCALAPPDATA "Programs\ArtCraft\$($AppSpec.AppDir)"),
                (Join-Path $env:LOCALAPPDATA "ArtCraft-Portable\$($AppSpec.AppDir)"),
                (Join-Path $env:LOCALAPPDATA $AppSpec.AppDir)
            )
        }
        foreach ($portableRoot in $scanRoots) {
            if (Test-Path -Path $portableRoot -PathType Container) {
                $nested = Get-ChildItem -Path $portableRoot -Filter $binExe -File -Recurse -ErrorAction SilentlyContinue | Select-Object -First 1
                if ($nested) {
                    return $nested.FullName
                }
            }
        }
    }

    if ($Required) {
        throw "$binExe não encontrado. Locais verificados: $($checked -join '; '). Defina `$env:$($AppSpec.EnvVar) ou instale o $($AppSpec.Name)."
    }
    return $null
}

function Resolve-EffectCraftCli {
    $ecSpec = $script:CraftSuiteCatalog | Where-Object { $_.Id -eq "effectcraft" } | Select-Object -First 1
    return (Resolve-CraftCli -AppSpec $ecSpec -Required)
}

function Resolve-CraftGatewayCli {
    foreach ($envVarName in @("CRAFT_AI_MCP", "CRAFT_GATEWAY_CLI")) {
        $envVal = [Environment]::GetEnvironmentVariable($envVarName)
        if (-not [string]::IsNullOrWhiteSpace($envVal) -and (Test-Path -Path $envVal -PathType Leaf)) {
            return (Resolve-Path $envVal).Path
        }
    }

    foreach ($cmdName in @("craft-ai-mcp.exe", "craft-ai-mcp")) {
        $cmd = Get-Command $cmdName -ErrorAction SilentlyContinue
        if ($cmd -and $cmd.Source -and (Test-Path -Path $cmd.Source -PathType Leaf)) {
            return (Resolve-Path $cmd.Source).Path
        }
    }

    $candidates = [System.Collections.Generic.List[string]]::new()
    if ($env:LOCALAPPDATA) {
        $candidates.Add((Join-Path $env:LOCALAPPDATA "Programs\ArtCraft\craft-ai-mcp.exe"))
        $candidates.Add((Join-Path $env:LOCALAPPDATA "Programs\ArtCraft\Launcher\craft-ai-mcp.exe"))
        $candidates.Add((Join-Path $env:LOCALAPPDATA "Programs\ArtCraft\Gateway\craft-ai-mcp.exe"))
        $candidates.Add((Join-Path $env:LOCALAPPDATA "ArtCraft\craft-ai-mcp.exe"))
        $candidates.Add((Join-Path $env:LOCALAPPDATA "craft-ai-mcp\craft-ai-mcp.exe"))
    }
    $candidates.Add("C:\Program Files\ArtCraft\craft-ai-mcp.exe")
    if ($env:ProgramFiles) {
        $pfCand = Join-Path $env:ProgramFiles "ArtCraft\craft-ai-mcp.exe"
        if ($candidates -notcontains $pfCand) {
            $candidates.Add($pfCand)
        }
    }
    if ($env:USERPROFILE) {
        $candidates.Add((Join-Path $env:USERPROFILE ".cargo\bin\craft-ai-mcp.exe"))
    }

    foreach ($cand in $candidates) {
        if (Test-Path -Path $cand -PathType Leaf) {
            return (Resolve-Path $cand).Path
        }
    }

    if ($env:LOCALAPPDATA) {
        $artCraftProg = Join-Path $env:LOCALAPPDATA "Programs\ArtCraft"
        if (Test-Path -Path $artCraftProg -PathType Container) {
            $nested = Get-ChildItem -Path $artCraftProg -Filter "craft-ai-mcp.exe" -File -Recurse -ErrorAction SilentlyContinue | Select-Object -First 1
            if ($nested) {
                return $nested.FullName
            }
        }
    }

    return $null
}

function Resolve-CraftAppFilter {
    param([string[]]$CraftApps = @())

    $validIds = @($script:CraftSuiteCatalog | ForEach-Object { $_.Id })
    $normalized = [System.Collections.Generic.List[string]]::new()
    $seen = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)

    if ($CraftApps) {
        foreach ($rawItem in $CraftApps) {
            if ([string]::IsNullOrWhiteSpace($rawItem)) { continue }
            foreach ($piece in ($rawItem -split ',')) {
                $clean = $piece.Trim().ToLowerInvariant()
                if (-not $clean) { continue }
                if ($validIds -notcontains $clean) {
                    throw "App desconhecido em -CraftApps: '$clean'. Valores aceitos: $($validIds -join ', ')."
                }
                if ($seen.Add($clean)) {
                    $normalized.Add($clean)
                }
            }
        }
    }

    return @($normalized.ToArray())
}

function Resolve-AutomationRoots {
    param(
        [Parameter(Mandatory)][string]$RepoRoot,
        [string[]]$ExtraWriteRoots = @(),
        [string[]]$ExtraReadRoots = @()
    )

    $repoRootSlash = ConvertTo-SlashPath $RepoRoot

    $editsDir = Join-Path $RepoRoot "edits"
    if (-not (Test-Path -Path $editsDir -PathType Container)) {
        New-Item -ItemType Directory -Path $editsDir -Force | Out-Null
    }
    $videosDir = Join-Path $env:USERPROFILE "Videos"
    $tempDir = [System.IO.Path]::GetTempPath()

    $rawWriteRoots = [System.Collections.Generic.List[string]]::new()
    $rawWriteRoots.Add($editsDir)
    $rawWriteRoots.Add($videosDir)
    $rawWriteRoots.Add($tempDir)
    if ($ExtraWriteRoots) {
        foreach ($extra in $ExtraWriteRoots) {
            if (-not [string]::IsNullOrWhiteSpace($extra)) {
                $rawWriteRoots.Add($extra)
            }
        }
    }

    $seenWriteRoots = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
    $writeRoots = [System.Collections.Generic.List[string]]::new()
    foreach ($candidateRoot in $rawWriteRoots) {
        $normalized = ConvertTo-SlashPath $candidateRoot
        if ($normalized -ieq $repoRootSlash) {
            throw "Por segurança, a raiz do código-fonte ('$repoRootSlash') não pode ser usada como --automation-write-root. Use '$repoRootSlash/edits' ou outro diretório de saída."
        }
        if ($seenWriteRoots.Add($normalized)) {
            $writeRoots.Add($normalized)
        }
    }

    $rawReadRoots = [System.Collections.Generic.List[string]]::new()
    $rawReadRoots.Add($env:USERPROFILE)
    if ($ExtraReadRoots) {
        foreach ($extraRead in $ExtraReadRoots) {
            if (-not [string]::IsNullOrWhiteSpace($extraRead)) {
                $rawReadRoots.Add($extraRead)
            }
        }
    }
    $libsConfigPath = Join-Path (Join-Path $env:USERPROFILE ".kdenlive-mcp") "libraries.json"
    if (Test-Path -Path $libsConfigPath -PathType Leaf) {
        try {
            $libsDoc = Get-Content -Path $libsConfigPath -Raw | ConvertFrom-Json
            if ($libsDoc -and $libsDoc.libraries) {
                foreach ($libItem in $libsDoc.libraries) {
                    if ($libItem.enabled -ne $false -and -not [string]::IsNullOrWhiteSpace($libItem.path) -and (Test-Path -Path $libItem.path -PathType Container)) {
                        $rawReadRoots.Add($libItem.path)
                    }
                }
            }
        } catch {
            Write-Warning "Não foi possível ler bibliotecas locais em $libsConfigPath ao configurar --automation-read-root."
        }
    }

    $seenReadRoots = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
    $readRoots = [System.Collections.Generic.List[string]]::new()
    foreach ($candidateRead in $rawReadRoots) {
        $normRead = ConvertTo-SlashPath $candidateRead
        if ($seenReadRoots.Add($normRead)) {
            $readRoots.Add($normRead)
        }
    }

    return [ordered]@{
        WriteRoots = @($writeRoots.ToArray())
        ReadRoots  = @($readRoots.ToArray())
    }
}

function Build-CraftServerArgs {
    param(
        [string[]]$BaseArgs = @(),
        [Parameter(Mandatory)][string[]]$WriteRoots,
        [Parameter(Mandatory)][string[]]$ReadRoots
    )

    $argsList = [System.Collections.Generic.List[string]]::new()
    if ($BaseArgs) {
        foreach ($baseArg in $BaseArgs) {
            $argsList.Add($baseArg)
        }
    }
    foreach ($wRoot in $WriteRoots) {
        $argsList.Add("--automation-write-root")
        $argsList.Add($wRoot)
    }
    foreach ($rRoot in $ReadRoots) {
        $argsList.Add("--automation-read-root")
        $argsList.Add($rRoot)
    }
    return @($argsList.ToArray())
}

function Update-PluginMcpConfig {
    param(
        [Parameter(Mandatory)][string]$PluginDir,
        [Parameter(Mandatory)][string]$RepoRoot,
        [string[]]$ExtraWriteRoots = @(),
        [string[]]$ExtraReadRoots = @(),
        [switch]$ConfigureEffectCraft,
        [switch]$ConfigureCraftSuite,
        [string[]]$CraftApps = @(),
        [switch]$UseCraftGateway
    )

    $kdenliveExeSlash = ConvertTo-SlashPath (Join-Path $PluginDir "bin\kdenlive-mcp.exe")
    $roots = Resolve-AutomationRoots -RepoRoot $RepoRoot -ExtraWriteRoots $ExtraWriteRoots -ExtraReadRoots $ExtraReadRoots
    $writeRoots = $roots.WriteRoots
    $readRoots = $roots.ReadRoots

    $managedCraftServers = [ordered]@{}
    $managedKeysToReplace = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
    [void]$managedKeysToReplace.Add("kdenlive")
    $modeLabel = "Dual-MCP"

    if ($ConfigureCraftSuite) {
        $modeLabel = "CraftSuite"
        [void]$managedKeysToReplace.Add("craft-suite")
        foreach ($spec in $script:CraftSuiteCatalog) {
            [void]$managedKeysToReplace.Add($spec.Id)
        }

        $gatewayUsed = $false
        if ($UseCraftGateway) {
            $gatewayCli = Resolve-CraftGatewayCli
            if ($gatewayCli) {
                $gatewaySlash = ConvertTo-SlashPath $gatewayCli
                $gatewayArgs = Build-CraftServerArgs -BaseArgs @() -WriteRoots $writeRoots -ReadRoots $readRoots
                $managedCraftServers["craft-suite"] = [ordered]@{
                    command = $gatewaySlash
                    args    = @($gatewayArgs)
                }
                $gatewayUsed = $true
                $modeLabel = "CraftSuite Gateway"
                Write-Host "    CraftSuite Gateway (craft-ai-mcp): $gatewaySlash" -ForegroundColor DarkGray
            } else {
                Write-Warning "craft-ai-mcp não encontrado (verificado CRAFT_AI_MCP, PATH, ArtCraft Launcher e Program Files). Fazendo fallback para registro individual dos apps CraftSuite detectados."
            }
        }

        if (-not $gatewayUsed) {
            $filterIds = Resolve-CraftAppFilter -CraftApps $CraftApps
            $targetSpecs = if ($filterIds.Count -gt 0) {
                @($script:CraftSuiteCatalog | Where-Object { $filterIds -contains $_.Id })
            } else {
                @($script:CraftSuiteCatalog)
            }

            foreach ($spec in $targetSpecs) {
                $cliPath = Resolve-CraftCli -AppSpec $spec
                if ($cliPath) {
                    $cliSlash = ConvertTo-SlashPath $cliPath
                    $baseArgs = if ($spec.UseGpuFlag) { @("mcp", "--headless", "--gpu") } else { @("mcp", "--headless") }
                    $srvArgs = Build-CraftServerArgs -BaseArgs $baseArgs -WriteRoots $writeRoots -ReadRoots $readRoots
                    $managedCraftServers[$spec.Id] = [ordered]@{
                        command = $cliSlash
                        args    = @($srvArgs)
                    }
                    Write-Host "    Detectado $($spec.Name) ($($spec.Id)): $cliSlash" -ForegroundColor DarkGray
                } elseif ($filterIds.Count -gt 0) {
                    Write-Warning "$($spec.Name) ($($spec.Binary)) solicitado via -CraftApps não foi encontrado (defina `$env:$($spec.EnvVar) ou instale o app)."
                }
            }

            if ($ConfigureEffectCraft -and -not $managedCraftServers.Contains("effectcraft")) {
                # Garante erro explícito compatível quando -ConfigureEffectCraft também foi solicitado
                $null = Resolve-EffectCraftCli
            }

            if ($managedCraftServers.Count -eq 0) {
                Write-Warning "Nenhum CLI da família ArtCraft / CraftSuite foi encontrado no sistema. mcp_config.json não foi sobrescrito."
                return
            }
        }
    } else {
        # Modo legado 100% compatível: -ConfigureEffectCraft
        [void]$managedKeysToReplace.Add("effectcraft")
        $ecCli = Resolve-EffectCraftCli
        $ecCliSlash = ConvertTo-SlashPath $ecCli
        $ecArgs = Build-CraftServerArgs -BaseArgs @("mcp", "--headless", "--gpu") -WriteRoots $writeRoots -ReadRoots $readRoots
        $managedCraftServers["effectcraft"] = [ordered]@{
            command = $ecCliSlash
            args    = @($ecArgs)
        }
        Write-Host "    EffectCraft CLI: $ecCliSlash" -ForegroundColor DarkGray
    }

    $mcpConfigPath = Join-Path $PluginDir "mcp_config.json"
    $existingServers = [ordered]@{}
    if (Test-Path -Path $mcpConfigPath -PathType Leaf) {
        $backupPath = "$mcpConfigPath.bak"
        Copy-Item -Path $mcpConfigPath -Destination $backupPath -Force
        Write-Host "    Backup criado: $backupPath" -ForegroundColor DarkGray
        try {
            $parsed = Get-Content -Path $mcpConfigPath -Raw | ConvertFrom-Json
            if ($parsed -and $parsed.mcpServers) {
                foreach ($prop in $parsed.mcpServers.PSObject.Properties) {
                    if (-not $managedKeysToReplace.Contains($prop.Name)) {
                        $existingServers[$prop.Name] = $prop.Value
                    }
                }
            }
        } catch {
            Write-Warning "Não foi possível ler servidores extras do mcp_config.json anterior (backup salvo em $backupPath)."
        }
    }

    $servers = [ordered]@{
        kdenlive = [ordered]@{
            command = $kdenliveExeSlash
            args    = @()
        }
    }
    foreach ($craftKey in $managedCraftServers.Keys) {
        $servers[$craftKey] = $managedCraftServers[$craftKey]
    }
    foreach ($extraKey in $existingServers.Keys) {
        $servers[$extraKey] = $existingServers[$extraKey]
    }

    $configObj = [ordered]@{
        mcpServers = $servers
    }

    $jsonText = ($configObj | ConvertTo-Json -Depth 10) + "`n"
    [System.IO.File]::WriteAllText($mcpConfigPath, $jsonText, [System.Text.UTF8Encoding]::new($false))

    $configuredNames = @($managedCraftServers.Keys) -join ", "
    Write-Host "    mcp_config.json ($modeLabel) atualizado em: $mcpConfigPath" -ForegroundColor Green
    Write-Host "    Servidores Craft configurados: $configuredNames" -ForegroundColor DarkGray
    Write-Host "    Write roots: $($writeRoots -join ', ')" -ForegroundColor DarkGray
    Write-Host "    Read roots:  $($readRoots -join ', ')" -ForegroundColor DarkGray
}

function Clear-OldBackups {
    param([Parameter(Mandatory)][string]$Directory)
    if (-not (Test-Path $Directory)) { return }
    Get-ChildItem -Path $Directory -Filter "*.old" -File -ErrorAction SilentlyContinue | ForEach-Object {
        try {
            Remove-Item -Path $_.FullName -Force -ErrorAction Stop
            Write-Host "    Limpo backup antigo: $($_.Name)" -ForegroundColor DarkGray
        } catch {
            # Ainda bloqueado por processo em execução; será limpo na próxima sincronização.
        }
    }
}

function Copy-ExeSafe {
    param(
        [Parameter(Mandatory)][string]$Source,
        [Parameter(Mandatory)][string]$Destination
    )
    $destDir = Split-Path -Parent $Destination
    if (-not (Test-Path $destDir)) {
        New-Item -ItemType Directory -Path $destDir -Force | Out-Null
    }
    Clear-OldBackups -Directory $destDir

    try {
        Copy-Item -Path $Source -Destination $Destination -Force -ErrorAction Stop
        return $false
    } catch {
        # Windows permite renomear um .exe em execução no mesmo volume para liberar o caminho final.
        if (Test-Path $Destination) {
            $oldBackup = "$Destination.old"
            if (Test-Path $oldBackup) {
                $stamp = Get-Date -Format "yyyyMMddHHmmss"
                $oldBackup = "$Destination.$stamp.old"
            }
            Move-Item -Path $Destination -Destination $oldBackup -Force -ErrorAction Stop
            Copy-Item -Path $Source -Destination $Destination -Force -ErrorAction Stop
            return $true
        }
        throw
    }
}

function Sync-MirrorDirectory {
    param(
        [Parameter(Mandatory)][string]$Source,
        [Parameter(Mandatory)][string]$Destination
    )
    if (-not (Test-Path $Source)) { return }
    if (-not (Test-Path $Destination)) {
        New-Item -ItemType Directory -Path $Destination -Force | Out-Null
    }

    $srcRoot = (Resolve-Path $Source).Path.TrimEnd('\', '/')
    $dstRoot = (Resolve-Path $Destination).Path.TrimEnd('\', '/')

    # 1. Cria subdiretórios e copia todos os arquivos atuais do repositório
    Get-ChildItem -Path $srcRoot -Recurse -Directory | ForEach-Object {
        $rel = $_.FullName.Substring($srcRoot.Length).TrimStart('\', '/')
        $targetSub = Join-Path $dstRoot $rel
        if (-not (Test-Path $targetSub)) {
            New-Item -ItemType Directory -Path $targetSub -Force | Out-Null
        }
    }
    Get-ChildItem -Path $srcRoot -Recurse -File | ForEach-Object {
        $rel = $_.FullName.Substring($srcRoot.Length).TrimStart('\', '/')
        $targetFile = Join-Path $dstRoot $rel
        $targetParent = Split-Path -Parent $targetFile
        if (-not (Test-Path $targetParent)) {
            New-Item -ItemType Directory -Path $targetParent -Force | Out-Null
        }
        Copy-Item -Path $_.FullName -Destination $targetFile -Force
    }

    # 2. Remove arquivos obsoletos no destino que não existem mais na origem
    Get-ChildItem -Path $dstRoot -Recurse -File | ForEach-Object {
        $rel = $_.FullName.Substring($dstRoot.Length).TrimStart('\', '/')
        $srcCand = Join-Path $srcRoot $rel
        if (-not (Test-Path $srcCand)) {
            Remove-Item -Path $_.FullName -Force
            Write-Host "    Removido obsoleto: $rel" -ForegroundColor DarkGray
        }
    }

    # 3. Remove diretórios obsoletos no destino (dos mais profundos para os mais rasos)
    Get-ChildItem -Path $dstRoot -Recurse -Directory |
        Sort-Object { $_.FullName.Length } -Descending |
        ForEach-Object {
            $rel = $_.FullName.Substring($dstRoot.Length).TrimStart('\', '/')
            $srcCand = Join-Path $srcRoot $rel
            if (-not (Test-Path $srcCand) -and (Test-Path -LiteralPath $_.FullName)) {
                Remove-Item -LiteralPath $_.FullName -Recurse -Force
                Write-Host "    Removida pasta obsoleta: $rel" -ForegroundColor DarkGray
            }
        }
}

Write-Host "==> Verificando versões..." -ForegroundColor Cyan
$cargoMatch = Select-String -Path $CargoToml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
$cargoVersion = if ($cargoMatch) { $cargoMatch.Matches.Groups[1].Value } else { "" }
$pluginMeta = Get-Content $PluginJson -Raw | ConvertFrom-Json
$pluginVersion = "$($pluginMeta.version)"

if (-not $cargoVersion -or -not $pluginVersion) {
    throw "Não foi possível extrair a versão de Cargo.toml ('$cargoVersion') ou plugin.json ('$pluginVersion')."
}
if ($cargoVersion -ne $pluginVersion) {
    throw "Versão divergente detectada: server-rs/Cargo.toml=$cargoVersion vs plugin.json=$pluginVersion. Sincronize as versões antes de compilar."
}
Write-Host "    Versão sincronizada: v$cargoVersion" -ForegroundColor Green

$cargoExe = Resolve-Cargo
Write-Host "==> Usando Cargo: $cargoExe" -ForegroundColor Cyan

Push-Location $ServerDir
try {
    if (-not $SkipTests) {
        Write-Host "==> Executando cargo test..." -ForegroundColor Cyan
        & $cargoExe test
        if ($LASTEXITCODE -ne 0) { throw "cargo test falhou (exit $LASTEXITCODE)." }
    }

    Write-Host "==> Compilando release (kdenlive-mcp.exe)..." -ForegroundColor Cyan
    & $cargoExe build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release falhou (exit $LASTEXITCODE)." }
} finally {
    Pop-Location
}

$BuiltExe = Join-Path $ServerDir "target\release\kdenlive-mcp.exe"
if (-not (Test-Path $BuiltExe)) {
    throw "Binário esperado não encontrado em: $BuiltExe"
}

Write-Host "==> Atualizando binário do repositório: $RepoExe" -ForegroundColor Cyan
$repoLocked = Copy-ExeSafe -Source $BuiltExe -Destination $RepoExe
Clear-OldBackups -Directory $RepoBinDir
if ($repoLocked) {
    Write-Warning "O binário do repositório estava em uso; versão anterior movida para .old."
}

$shouldConfigureMcp = ($ConfigureEffectCraft -or $ConfigureCraftSuite)
if ($UseCraftGateway -and -not $ConfigureCraftSuite) {
    Write-Warning "-UseCraftGateway só tem efeito quando combinado com -ConfigureCraftSuite."
}

if (-not $NoSync) {
    if (-not (Test-Path $PluginDir)) {
        Write-Warning "Pasta do plugin instalado não encontrada em '$PluginDir'. Pulando sync."
    } else {
        Write-Host "==> Sincronizando plugin instalado em: $PluginDir" -ForegroundColor Cyan
        $pluginBinDir = Join-Path $PluginDir "bin"
        $pluginExe = Join-Path $pluginBinDir "kdenlive-mcp.exe"
        $pluginLocked = Copy-ExeSafe -Source $BuiltExe -Destination $pluginExe
        Clear-OldBackups -Directory $pluginBinDir

        foreach ($file in @("plugin.json", "README.md", "LICENSE")) {
            $srcFile = Join-Path $RepoRoot $file
            if (Test-Path $srcFile) {
                Copy-Item -Path $srcFile -Destination (Join-Path $PluginDir $file) -Force
            }
        }
        foreach ($folder in @("assets", "skills")) {
            $srcFolder = Join-Path $RepoRoot $folder
            $dstFolder = Join-Path $PluginDir $folder
            Sync-MirrorDirectory -Source $srcFolder -Destination $dstFolder
        }

        $dstMotionDir = Join-Path $PluginDir "assets\motion"
        if (Test-Path -Path $dstMotionDir -PathType Container) {
            $ecprojCount = @(Get-ChildItem -Path $dstMotionDir -Filter "*.ecproj" -File -ErrorAction SilentlyContinue).Count
            $ectemplateCount = @(Get-ChildItem -Path $dstMotionDir -Filter "*.ectemplate" -File -ErrorAction SilentlyContinue).Count
            $hasCatalog = Test-Path -Path (Join-Path $dstMotionDir "catalog.json") -PathType Leaf
            Write-Host "    assets/motion sincronizado: $ecprojCount .ecproj, $ectemplateCount .ectemplate, catalog.json=$hasCatalog" -ForegroundColor DarkGray
        }

        $dstSkillsDir = Join-Path $PluginDir "skills"
        if (Test-Path -Path $dstSkillsDir -PathType Container) {
            $skillFiles = @(Get-ChildItem -Path $dstSkillsDir -Filter "SKILL.md" -File -Recurse -ErrorAction SilentlyContinue)
            $skillNames = @($skillFiles | ForEach-Object { Split-Path -Leaf $_.DirectoryName } | Sort-Object)
            Write-Host "    skills sincronizado ($($skillFiles.Count)): $($skillNames -join ', ')" -ForegroundColor DarkGray
        }

        if ($shouldConfigureMcp) {
            if ($ConfigureCraftSuite) {
                Write-Host "==> Configurando servidores MCP ArtCraft / CraftSuite..." -ForegroundColor Cyan
            } else {
                Write-Host "==> Configurando servidor MCP paralelo EffectCraft..." -ForegroundColor Cyan
            }
            Update-PluginMcpConfig `
                -PluginDir $PluginDir `
                -RepoRoot $RepoRoot `
                -ExtraWriteRoots $ExtraWriteRoots `
                -ExtraReadRoots $ExtraReadRoots `
                -ConfigureEffectCraft:$ConfigureEffectCraft `
                -ConfigureCraftSuite:$ConfigureCraftSuite `
                -CraftApps $CraftApps `
                -UseCraftGateway:$UseCraftGateway
        } else {
            Write-Host "    mcp_config.json local preservado." -ForegroundColor DarkGray
        }

        if ($pluginLocked) {
            Write-Warning "kdenlive-mcp.exe do plugin estava em execução (antigo movido para .old). Reinicie/recarregue o Antigravity para ativar a v$cargoVersion."
        } else {
            Write-Host "==> Plugin sincronizado com sucesso para v$cargoVersion!" -ForegroundColor Green
        }
    }
} elseif ($shouldConfigureMcp) {
    if (Test-Path $PluginDir) {
        if ($ConfigureCraftSuite) {
            Write-Host "==> Configurando servidores MCP ArtCraft / CraftSuite (-NoSync ativo)..." -ForegroundColor Cyan
        } else {
            Write-Host "==> Configurando servidor MCP paralelo EffectCraft (-NoSync ativo)..." -ForegroundColor Cyan
        }
        Update-PluginMcpConfig `
            -PluginDir $PluginDir `
            -RepoRoot $RepoRoot `
            -ExtraWriteRoots $ExtraWriteRoots `
            -ExtraReadRoots $ExtraReadRoots `
            -ConfigureEffectCraft:$ConfigureEffectCraft `
            -ConfigureCraftSuite:$ConfigureCraftSuite `
            -CraftApps $CraftApps `
            -UseCraftGateway:$UseCraftGateway
    } else {
        Write-Warning "Pasta do plugin instalado não encontrada em '$PluginDir'. Não foi possível configurar os servidores MCP Craft."
    }
}

$sizeKB = [Math]::Round((Get-Item $RepoExe).Length / 1KB, 1)
Write-Host "==> Concluído! kdenlive-mcp.exe v$cargoVersion ($sizeKB KB)" -ForegroundColor Green
