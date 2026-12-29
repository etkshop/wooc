//! Windows external preview uses disposable copies, never the mail archive.
//! Old copies are removed conservatively; open/modified files are left alone.
use std::path::Path;
use std::time::{Duration,SystemTime};
const PREFIX:&str="barabachka-preview-v2-";
const RETENTION:Duration=Duration::from_secs(7*24*60*60);
const EXTENSIONS:&[&str]=&["pdf","png","jpg","jpeg","gif","webp","bmp","txt","csv","rtf","doc","docx","xls","xlsx","ppt","pptx","odt","ods","odp"];

pub(super) fn safe_name(filename:&str)->Result<String,String>{
    let name=filename.rsplit(['/', '\\']).next().unwrap_or("");
    // No ADS, device names, trailing spaces/dots or ambiguous suffixes in the external file.
    if name.contains(':')||name.chars().any(char::is_control)||name.ends_with([' ','.']){
        return Err("Небезопасное имя вложения. Сохраните файл вручную.".into());
    }
    let extension=Path::new(name).extension().and_then(|v|v.to_str()).unwrap_or("").to_ascii_lowercase();
    if !EXTENSIONS.contains(&extension.as_str()){
        return Err("Предпросмотр этого типа файла недоступен. Сохраните вложение.".into());
    }
    Ok(format!("attachment.{extension}"))
}
pub(super) fn dir_name(pid:u32,stamp:u128)->String{format!("{PREFIX}{pid}-{stamp}")}
fn owned_dir(name:&str)->bool{
    name.strip_prefix(PREFIX).and_then(|s|s.split_once('-')).is_some_and(|(pid,stamp)|pid.parse::<u32>().is_ok()&&stamp.parse::<u128>().is_ok())
}
fn stale(metadata:&std::fs::Metadata,now:SystemTime)->bool{
    metadata.modified().ok().and_then(|v|now.duration_since(v).ok()).is_some_and(|age|age>=RETENTION)
}
fn plain(metadata:&std::fs::Metadata)->bool{
    if metadata.file_type().is_symlink(){return false;}
    #[cfg(windows)] {
        use std::os::windows::fs::MetadataExt;
        // Reject all reparse points, including directory junctions.
        if metadata.file_attributes()&0x400!=0{return false;}
    }
    true
}
pub(super) fn cleanup(root:&Path,now:SystemTime){
    let Ok(dirs)=std::fs::read_dir(root)else{return;};
    for entry in dirs.flatten(){
        if !owned_dir(&entry.file_name().to_string_lossy()){continue;}
        let path=entry.path();
        let Ok(meta)=std::fs::symlink_metadata(&path)else{continue;};
        if !meta.is_dir()||!plain(&meta)||!stale(&meta,now){continue;}
        let Ok(entries)=std::fs::read_dir(&path)else{continue;};
        // Never recursively delete an unknown directory or unrelated user file.
        let Ok(files)=entries.collect::<Result<Vec<_>,_>>()else{continue;};
        if files.is_empty(){let _=std::fs::remove_dir(&path);continue;}
        if files.len()!=1{continue;}
        let file=&files[0];
        let name=file.file_name();
        let Some(name)=name.to_str()else{continue;};
        if safe_name(name).ok().as_deref()!=Some(name){continue;}
        let Ok(meta)=std::fs::symlink_metadata(file.path())else{continue;};
        if meta.is_file()&&plain(&meta)&&stale(&meta,now)&&std::fs::remove_file(file.path()).is_ok(){
            let _=std::fs::remove_dir(&path);
        }
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn preview_name_is_safe_and_preserves_extension(){
        assert_eq!(safe_name("C:\\folder\\КП.PDF").unwrap(),"attachment.pdf");
        assert_eq!(safe_name("CON.xlsx").unwrap(),"attachment.xlsx");
        assert!(safe_name("document.pdf:stream.pdf").is_err());
        assert!(safe_name("document.pdf.exe").is_err());
        assert!(safe_name("document.pdf ").is_err());
    }
    #[test]fn cleanup_only_owns_versioned_preview_dirs(){
        assert!(owned_dir(&dir_name(123,456)));
        assert!(!owned_dir("barabachka-preview-123-456"));
        assert!(!owned_dir("barabachka-preview-v2-123-456-other"));
        assert!(!owned_dir("barabachka-preview-v2-backup"));
    }
    #[test]fn cleanup_preserves_recent_and_unrelated_files(){
        let root=std::env::temp_dir().join(format!("barabachka-preview-test-{}-{}",std::process::id(),SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos()));
        let own=root.join(dir_name(1,2));let unrelated=root.join("other");
        std::fs::create_dir_all(&own).unwrap();std::fs::create_dir_all(&unrelated).unwrap();
        std::fs::write(own.join("attachment.pdf"),b"copy").unwrap();
        std::fs::write(unrelated.join("attachment.pdf"),b"user").unwrap();
        cleanup(&root,SystemTime::now());assert!(own.exists());
        cleanup(&root,SystemTime::now()+RETENTION+Duration::from_secs(60));assert!(!own.exists());assert!(unrelated.exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
