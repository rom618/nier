//! The Windows PowerShell script of a command line; apart from the Windows layer so that it is tested everywhere.

const BEFORE: &str = "[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false\r\n";
// `$LASTEXITCODE` is empty or old when no program ran last. Windows PowerShell also calls a failure a program
// that wrote on a stderr the line redirected, whatever its code.
const AFTER: &str = "\r\nif ($? -or ($LASTEXITCODE -eq 0 -and \"$($Error[0].FullyQualifiedErrorId)\" -like 'NativeCommandError*')) { exit 0 }\r\nif ($LASTEXITCODE) { exit $LASTEXITCODE }\r\nexit 1\r\n";

/// `text`, run by a script that ends with 0 when its last statement succeeded.
pub fn script(text: &str) -> String {
    format!("{BEFORE}{text}{AFTER}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_ends_on_the_last_statement_not_on_an_old_exit_code() {
        assert_eq!(
            script("gh run list"),
            "[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false\r\n\
             gh run list\r\n\
             if ($? -or ($LASTEXITCODE -eq 0 -and \"$($Error[0].FullyQualifiedErrorId)\" -like 'NativeCommandError*')) { exit 0 }\r\n\
             if ($LASTEXITCODE) { exit $LASTEXITCODE }\r\n\
             exit 1\r\n"
        );
    }
}
