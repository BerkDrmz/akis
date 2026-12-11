# Akış Windows PowerShell Modülü (§13 #25)
# Yerel Akış Otomasyon API'si (127.0.0.1:17420) üzerinden indirme yönetimi.

function Get-AkisHeaders {
    param([Parameter(Mandatory)][string]$Token)
    return @{
        "Authorization" = "Bearer $Token"
        "Content-Type"  = "application/json"
    }
}

function Get-AkisDownloads {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$Token,
        [string]$BaseUrl = "http://127.0.0.1:17420"
    )
    Invoke-RestMethod -Uri "$BaseUrl/api/v1/downloads" -Headers (Get-AkisHeaders -Token $Token) -Method Get
}

function Add-AkisDownload {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$Url,
        [Parameter(Mandatory)][string]$Token,
        [string]$Name,
        [switch]$Queue,
        [string]$BaseUrl = "http://127.0.0.1:17420"
    )
    $body = @{ url = $Url; queue = [bool]$Queue }
    if ($Name) { $body.name = $Name }
    Invoke-RestMethod -Uri "$BaseUrl/api/v1/downloads" -Headers (Get-AkisHeaders -Token $Token) -Method Post -Body ($body | ConvertTo-Json)
}

function Suspend-AkisDownload {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][int64]$Id,
        [Parameter(Mandatory)][string]$Token,
        [string]$BaseUrl = "http://127.0.0.1:17420"
    )
    Invoke-RestMethod -Uri "$BaseUrl/api/v1/downloads/$Id/pause" -Headers (Get-AkisHeaders -Token $Token) -Method Post
}

function Resume-AkisDownload {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][int64]$Id,
        [Parameter(Mandatory)][string]$Token,
        [string]$BaseUrl = "http://127.0.0.1:17420"
    )
    Invoke-RestMethod -Uri "$BaseUrl/api/v1/downloads/$Id/resume" -Headers (Get-AkisHeaders -Token $Token) -Method Post
}

function Get-AkisStats {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$Token,
        [string]$BaseUrl = "http://127.0.0.1:17420"
    )
    Invoke-RestMethod -Uri "$BaseUrl/api/v1/stats" -Headers (Get-AkisHeaders -Token $Token) -Method Get
}

Export-ModuleMember -Function Get-AkisDownloads, Add-AkisDownload, Suspend-AkisDownload, Resume-AkisDownload, Get-AkisStats
