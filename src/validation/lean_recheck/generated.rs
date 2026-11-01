use super::*;

/// Compile the generated obligation modules before the independent replay gate.
pub fn check_generated(
    session: &mut Session,
    project: &Path,
    case: &Path,
    stem: &str,
    directory: &str,
) -> Result<Value> {
    let result = (|| -> Result<Value> {
        let project = project.canonicalize()?;
        let case = case.canonicalize()?;
        let manifest: Value = serde_json::from_slice(&fs::read(
            case.join("generated").join(format!("{stem}.json")),
        )?)?;
        let obligations = manifest["obligations"]
            .as_array()
            .context("No generated proof obligations exist")?;
        ensure!(
            !obligations.is_empty(),
            "The generated proof obligations are empty"
        );
        let cached = fs::read_to_string(project.join(".vermilion/lean-path"))?;
        let paths = std::env::join_paths(
            [case.clone(), project.join(".lake/build/lib/lean")]
                .into_iter()
                .chain(std::env::split_paths(cached.trim())),
        )?;
        let paths = paths
            .to_str()
            .context("The generated Lean path is not UTF-8")?;
        let mut modules = BTreeMap::new();
        let mut roots = Vec::new();
        if let (Some(module), Some(source)) = (
            manifest["specs_module"].as_str(),
            manifest["specs_lean"].as_str(),
        ) {
            modules.insert(module.to_owned(), PathBuf::from(source));
        }
        for obligation in obligations {
            let name = obligation["name"]
                .as_str()
                .context("No generated theorem name exists")?;
            ensure!(valid_name(name), "Invalid generated theorem name");
            roots.push(name.to_owned());
            let source = PathBuf::from(
                obligation["lean_file"]
                    .as_str()
                    .context("No generated theorem source exists")?,
            )
            .canonicalize()?;
            let relative = source
                .strip_prefix(&case)
                .context("A generated proof source escaped its case")?;
            let module = relative
                .with_extension("")
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(".");
            ensure!(valid_name(&module), "Invalid generated module name");
            modules.insert(module, source);
        }
        let lean = super::super::tools::locate(None, "lean")?;
        let plugin = ["libcvc5_cvc5.dylib", "libcvc5_cvc5.so"]
            .into_iter()
            .map(|name| {
                project
                    .join(".lake/packages/cvc5/.lake/build/lib")
                    .join(name)
            })
            .find(|path| path.is_file())
            .context("The Lean cvc5 plugin is absent")?;
        for (module, source) in &modules {
            let source = source.canonicalize()?;
            ensure!(
                source.starts_with(&case),
                "A generated proof source escaped its case"
            );
            let output = case.join(module.replace('.', "/")).with_extension("olean");
            fs::create_dir_all(
                output
                    .parent()
                    .context("No generated module parent exists")?,
            )?;
            let mut command = command(&lean, &project, paths);
            command
                .arg("-R")
                .arg(&case)
                .arg(format!("--plugin={}", plugin.display()))
                .arg("-o")
                .arg(output)
                .arg(source);
            let output = session.run("lean-recheck-generated-module", &mut command)?;
            if !process_passed(&output) {
                return Ok(json!({"outcome":process_outcome(&output),"process":output}));
            }
        }
        let source = modules
            .keys()
            .map(|module| format!("import {module}\n"))
            .collect::<String>();
        fs::write(case.join("KernelClaims.lean"), source)?;
        let mut command = command(&lean, &case, paths);
        command.args(["-o", "KernelClaims.olean", "KernelClaims.lean"]);
        let output = session.run("lean-recheck-generated-closure", &mut command)?;
        if !process_passed(&output) {
            return Ok(json!({"outcome":process_outcome(&output),"process":output}));
        }
        check(session, &project, paths, "KernelClaims", &roots, directory)
    })();
    match result {
        Ok(value) => Ok(value),
        Err(error) => {
            let value = json!({"schema":1,"outcome":"unavailable","detail":format!("{error:#}")});
            session.write(&format!("{directory}/recheck.json"), &value)?;
            Ok(value)
        }
    }
}
