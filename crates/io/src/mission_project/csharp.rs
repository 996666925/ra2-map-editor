//! .NET CLI scaffolding and compilation for the SDK's vera-mod template.

use super::{ExtensionConfig, ModuleKind, ProjectConfig, ProjectLanguage, process::command_path};
use anyhow::{Context, Result, ensure};
use ra2_map_i18n::tr;
use std::{
    fs, io,
    path::Path,
    process::{Command, Output, Stdio},
};

pub(super) const OUTPUT_DIRECTORY: &str = "build";

pub(super) fn is_project(project: &Path) -> Result<bool> {
    Ok(project.join("Mod.slnx").try_exists()?)
}

fn dotnet_command() -> Command {
    let mut command = Command::new("dotnet");
    command.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
}

fn command_output(
    command: &mut Command,
    run: &mut impl FnMut(&mut Command) -> io::Result<Output>,
) -> Result<Output> {
    run(command)
        .with_context(|| tr!(scripting.could_not_start_dotnet))
        .map_err(|error| {
            if error
                .downcast_ref::<io::Error>()
                .is_some_and(|error| error.kind() == io::ErrorKind::NotFound)
            {
                error.context(tr!(scripting.install_net_sdk_10_newer_restart))
            } else {
                error
            }
        })
}

fn run_command(
    command: &mut Command,
    run: &mut impl FnMut(&mut Command) -> io::Result<Output>,
) -> Result<()> {
    check_output(command_output(command, run)?)
}

fn check_output(output: Output) -> Result<()> {
    ensure!(
        output.status.success(),
        tr!(
            scripting.dotnet_failed_status_stdout_stderr,
            status = output.status,
            stdout = String::from_utf8_lossy(&output.stdout).trim(),
            stderr = String::from_utf8_lossy(&output.stderr).trim()
        ),
    );
    Ok(())
}

pub(super) fn create_project(target: &Path) -> Result<()> {
    create_using(target, super::process::output)
}

fn create_using(
    target: &Path,
    mut run: impl FnMut(&mut Command) -> io::Result<Output>,
) -> Result<()> {
    // Own the directory before invoking the CLI; never overwrite user files.
    fs::create_dir(target).with_context(|| target.display().to_string())?;
    let result = (|| {
        let target = target
            .canonicalize()
            .context(tr!(scripting.open_new_c_project_directory))?;
        // A dry run checks availability without creating any project files. Reuse
        // installed templates offline; only contact NuGet if the template is missing.
        let mut probe = dotnet_command();
        probe.current_dir(command_path(&target)).args([
            "new",
            "vera-mod",
            "--output",
            ".",
            "--dry-run",
        ]);
        let probe_output = command_output(&mut probe, &mut run)
            .context(tr!(scripting.check_c_extension_template))?;
        // dotnet new returns 103 when no matching template is installed.
        if probe_output.status.code() == Some(103) {
            let mut install = dotnet_command();
            install.current_dir(command_path(&target)).args([
                "new",
                "install",
                "Vera20k.Templates",
                "--prerelease",
            ]);
            run_command(&mut install, &mut run)
                .context(tr!(scripting.automatically_install_c_extension_template))?;
        } else {
            check_output(probe_output).context(tr!(scripting.check_c_extension_template))?;
        }
        let mut command = dotnet_command();
        command
            .current_dir(command_path(&target))
            .args(["new", "vera-mod", "--output", "."]);
        run_command(&mut command, &mut run).context(tr!(scripting.create_c_extension))?;
        read_config(&target).context(tr!(scripting.vera_mod_template_did_not_create))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(target);
    }
    result
}

pub(super) fn read_config(project: &Path) -> Result<ExtensionConfig> {
    let mut modules = Vec::new();
    for (directory, kind) in [("Rules", ModuleKind::Rules), ("Ui", ModuleKind::Ui)] {
        let path = project
            .join(directory)
            .canonicalize()
            .context(tr!(scripting.missing_c_module_directory))?;
        ensure!(
            path.starts_with(project),
            tr!(scripting.c_module_directory_stay_inside_project)
        );
        modules.push((path, ProjectConfig { kind }));
    }
    Ok(ExtensionConfig {
        language: ProjectLanguage::CSharp,
        modules,
    })
}

pub(super) fn compile(project: &Path, output: &Path) -> Result<()> {
    compile_using(project, output, super::process::output)
}

// MSBuild treats commas and semicolons as property separators even when
// Command passes the entire switch as one argument. Escape percent first so
// literal strings such as "%3B" are not decoded into a different directory.
fn output_property(path: &Path) -> String {
    let value = command_path(path)
        .to_string_lossy()
        .replace('%', "%25")
        .replace(';', "%3B")
        .replace(',', "%2C");
    format!("-p:VeraOutputDirectory={value}")
}

fn compile_using(
    project: &Path,
    output: &Path,
    mut run: impl FnMut(&mut Command) -> io::Result<Output>,
) -> Result<()> {
    let mut command = dotnet_command();
    command
        .current_dir(command_path(project))
        .args(["build", "Mod.slnx", "--configuration", "Release"])
        .arg(output_property(output));
    run_command(&mut command, &mut run)
        .map_err(|error| {
            if project.as_os_str().as_encoded_bytes().contains(&b';') {
                error.context(tr!(scripting.c_project_path_contains_try_path))
            } else {
                error
            }
        })
        .context(tr!(scripting.build_c_extension))
}

#[cfg(test)]
mod tests;
