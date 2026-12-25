<#
.SYNOPSIS
    Compila o servidor Rust (kdenlive-mcp.exe), executa testes, sincroniza o plugin instalado do Antigravity e opcionalmente configura o servidor MCP paralelo EffectCraft.
.DESCRIPTION
    1. Localiza cargo.exe (PATH ou %USERPROFILE%\.cargo\bin).
    2. Valida consistência ESTRITA de versão entre server-rs/Cargo.toml e plugin.json (falha em caso de divergência).
    3. Executa `cargo test` (salvo -SkipTests) e `cargo build --release`.
    4. Atualiza `bin/kdenlive-mcp.exe` no repositório e limpa backups `.old` desbloqueados (incluindo `kdenlive-mcp.exe.old`).
    5. Espelha `bin/`, `assets/` (incluindo `assets/motion/*.ecproj`, `*.ectemplate` e `catalog.json`), `skills/`, `plugin.json`, `README.md` e `LICENSE` para o plugin instalado
       (removendo arquivos obsoletos deletados do repo).
    6. Quando `-ConfigureEffectCraft` for passado, localiza `effectcraft-cli.exe`, cria backup `mcp_config.json.bak` e atualiza o `mcp_config.json` do plugin instalado em modo Dual-MCP (`kdenlive` + `effectcraft`) com roots seguros (`<RepoRoot>/edits`, `<UserProfile>/Videos`, `<Temp>` e `-ExtraWriteRoots`, bloqueando a raiz do código-fonte). Sem `-ConfigureEffectCraft`, preserva o `mcp_config.json` local do plugin.
#>
[CmdletBinding()]
param(
    [switch]$SkipTests,
    [switch]$NoSync,
    [switch]$ConfigureEffectCraft,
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
$ServerDir = Join-Path $RepoRoot "server-rs"
$RepoBinDir = Join-Path $RepoRoot "bin"
$RepoExe = Join-Path $RepoBinDir "kdenlive-mcp.exe"
$CargoToml = Join-Path $ServerDir "Cargo.toml"
$PluginJson = Join-Path $RepoRoot "plugin.json"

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

function Resolve-EffectCraftCli {
    $checked = [System.Collections.Generic.List[string]]::new()

    if ($env:EFFECTCRAFT_CLI) {
        $checked.Add("EFFECTCRAFT_CLI=$($env:EFFECTCRAFT_CLI)")
        if (Test-Path -Path $env:EFFECTCRAFT_CLI -PathType Leaf) {
            return (Resolve-Path $env:EFFECTCRAFT_CLI).Path
        }
    }

    foreach ($cmdName in @("effectcraft-cli.exe", "effectcraft-cli")) {
        $cmd = Get-Command $cmdName -ErrorAction SilentlyContinue
        if ($cmd -and $cmd.Source -and (Test-Path -Path $cmd.Source -PathType Leaf)) {
            return (Resolve-Path $cmd.Source).Path
        }
    }
    $checked.Add("PATH (effectcraft-cli.exe)")

    $candidates = @()
    if ($env:LOCALAPPDATA) {
        $candidates += (Join-Path $env:LOCALAPPDATA "Programs\ArtCraft\EffectCraft\effectcraft-cli.exe")
        $candidates += (Join-Path $env:LOCALAPPDATA "EffectCraft\effectcraft-cli.exe")
    }
    $candidates += "C:\Program Files\ArtCraft\EffectCraft\effectcraft-cli.exe"
    if ($env:ProgramFiles) {
        $pfCandidate = Join-Path $env:ProgramFiles "ArtCraft\EffectCraft\effectcraft-cli.exe"
        if ($candidates -notcontains $pfCandidate) {
            $candidates += $pfCandidate
        }
    }

    foreach ($cand in $candidates) {
        $checked.Add($cand)
        if (Test-Path -Path $cand -PathType Leaf) {
            return (Resolve-Path $cand).Path
        }
    }

    # Busca fallback em instalações portáteis dentro de %LOCALAPPDATA%\EffectCraft
    if ($env:LOCALAPPDATA) {
        $localEcDir = Join-Path $env:LOCALAPPDATA "EffectCraft"
        if (Test-Path -Path $localEcDir -PathType Container) {
            $nested = Get-ChildItem -Path $localEcDir -Filter "effectcraft-cli.exe" -File -Recurse -ErrorAction SilentlyContinue | Select-Object -First 1
            if ($nested) {
                return $nested.FullName
            }
        }
    }

    throw "effectcraft-cli.exe não encontrado. Locais verificados: $($checked -join '; '). Defina `$env:EFFECTCRAFT_CLI ou instale o EffectCraft."
}

function Update-PluginMcpConfig {
    param(
        [Parameter(Mandatory)][string]$PluginDir,
        [Parameter(Mandatory)][string]$RepoRoot,
        [string[]]$ExtraWriteRoots = @(),
        [string[]]$ExtraReadRoots = @()
    )

    $ecCli = Resolve-EffectCraftCli
    $kdenliveExeSlash = ConvertTo-SlashPath (Join-Path $PluginDir "bin\kdenlive-mcp.exe")
    $ecCliSlash = ConvertTo-SlashPath $ecCli
    $repoRootSlash = ConvertTo-SlashPath $RepoRoot

    $editsDir = Join-Path $RepoRoot "edits"
    if (-not (Test-Path -Path $editsDir -PathType Container)) {
        New-Item -ItemType Directory -Path $editsDir -Force | Out-Null
    }
    $videosDir = Join-Path $env:USERPROFILE "Videos"
    $tempDir = [System.IO.Path]::GetTempPath()
    $userProfileSlash = ConvertTo-SlashPath $env:USERPROFILE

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

    $ecArgs = [System.Collections.Generic.List[string]]::new()
    $ecArgs.Add("mcp")
    $ecArgs.Add("--headless")
    $ecArgs.Add("--gpu")
    foreach ($wRoot in $writeRoots) {
        $ecArgs.Add("--automation-write-root")
        $ecArgs.Add($wRoot)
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
            $ecArgs.Add("--automation-read-root")
            $ecArgs.Add($normRead)
        }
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
                    if ($prop.Name -ne "kdenlive" -and $prop.Name -ne "effectcraft") {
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
        effectcraft = [ordered]@{
            command = $ecCliSlash
            args    = @($ecArgs.ToArray())
        }
    }
    foreach ($extraKey in $existingServers.Keys) {
        $servers[$extraKey] = $existingServers[$extraKey]
    }

    $configObj = [ordered]@{
        mcpServers = $servers
    }

    $jsonText = ($configObj | ConvertTo-Json -Depth 10) + "`n"
    [System.IO.File]::WriteAllText($mcpConfigPath, $jsonText, [System.Text.UTF8Encoding]::new($false))

    Write-Host "    mcp_config.json Dual-MCP atualizado em: $mcpConfigPath" -ForegroundColor Green
    Write-Host "    EffectCraft CLI: $ecCliSlash" -ForegroundColor DarkGray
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
            if (-not (Test-Path $srcCand)) {
                Remove-Item -Path $_.FullName -Recurse -Force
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

        if ($ConfigureEffectCraft) {
            Write-Host "==> Configurando servidor MCP paralelo EffectCraft..." -ForegroundColor Cyan
            Update-PluginMcpConfig -PluginDir $PluginDir -RepoRoot $RepoRoot -ExtraWriteRoots $ExtraWriteRoots -ExtraReadRoots $ExtraReadRoots
        } else {
            Write-Host "    mcp_config.json local preservado." -ForegroundColor DarkGray
        }

        if ($pluginLocked) {
            Write-Warning "kdenlive-mcp.exe do plugin estava em execução (antigo movido para .old). Reinicie/recarregue o Antigravity para ativar a v$cargoVersion."
        } else {
            Write-Host "==> Plugin sincronizado com sucesso para v$cargoVersion!" -ForegroundColor Green
        }
    }
} elseif ($ConfigureEffectCraft) {
    if (Test-Path $PluginDir) {
        Write-Host "==> Configurando servidor MCP paralelo EffectCraft (-NoSync ativo)..." -ForegroundColor Cyan
        Update-PluginMcpConfig -PluginDir $PluginDir -RepoRoot $RepoRoot -ExtraWriteRoots $ExtraWriteRoots
    } else {
        Write-Warning "Pasta do plugin instalado não encontrada em '$PluginDir'. Não foi possível configurar o EffectCraft."
    }
}

$sizeKB = [Math]::Round((Get-Item $RepoExe).Length / 1KB, 1)
Write-Host "==> Concluído! kdenlive-mcp.exe v$cargoVersion ($sizeKB KB)" -ForegroundColor Green
