# Throws if anyone but administrators, or the user running this, could replace the
# program at $Path: by changing it, adding files beside it or swapping a parent folder.
function Assert-Protected([string]$Path) {
    $trusted = @(
        'S-1-5-18'     # SYSTEM
        'S-1-5-32-544' # Administrators
        'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464' # TrustedInstaller
        [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    )
    $sid = [Security.Principal.SecurityIdentifier]
    $genericWriteOrAll = 0x50000000
    $replace = [int][Security.AccessControl.FileSystemRights]'Delete, DeleteSubdirectoriesAndFiles, ChangePermissions, TakeOwnership' -bor $genericWriteOrAll
    $write = $replace -bor [int][Security.AccessControl.FileSystemRights]'WriteData, AppendData'

    $program = Get-Item -LiteralPath $Path -Force
    $folder = $program.Directory
    $checks = @(@{ Item = $program; Rights = $write }, @{ Item = $folder; Rights = $write })
    # Being able to add a folder higher up, as Windows allows in C:\, is harmless.
    for ($parent = $folder.Parent; $parent; $parent = $parent.Parent) {
        $checks += @{ Item = $parent; Rights = $replace }
    }

    foreach ($check in $checks) {
        $name = $check.Item.FullName
        $acl = Get-Acl -LiteralPath $name
        $others = @($acl.GetAccessRules($true, $true, $sid) | Where-Object {
            $_.AccessControlType -eq 'Allow' -and
            -not ($_.PropagationFlags -band [Security.AccessControl.PropagationFlags]::InheritOnly) -and
            ([int]$_.FileSystemRights -band $check.Rights)
        } | ForEach-Object { $_.IdentityReference.Value })
        $others += $acl.GetOwner($sid).Value
        $others = $others | Where-Object { $_ -notin $trusted } | Select-Object -Unique
        if ($others) { throw "Not safe to run as administrator: $name can be changed by $($others -join ', ')" }
    }
}
