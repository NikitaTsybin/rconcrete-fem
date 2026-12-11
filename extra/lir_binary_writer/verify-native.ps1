param([Parameter(Mandatory=$true)][string]$InputPath,[Parameter(Mandatory=$true)][string]$ReportPath,[Parameter(Mandatory=$true)][string]$ResavePath)
$ErrorActionPreference='Stop'
'PID='+$PID
Add-Type -TypeDefinition @"
using System;
using System.Text;
using System.Globalization;
using System.Runtime.InteropServices;
[ComImport,Guid("b2ab82d6-fdaf-4d75-b349-1ced429b0350"),InterfaceType(ComInterfaceType.InterfaceIsIDispatch)]
public interface IQaReadAllTable {
 [DispId(11)] void GetContents([In, Out, MarshalAs(UnmanagedType.Struct)] ref object value);
}
[ComImport,Guid("9050a07a-cda4-4d7f-91c2-649df43f0e2c"),InterfaceType(ComInterfaceType.InterfaceIsIDispatch)]
public interface IQaOpenDocument {
 [DispId(1)] [return: MarshalAs(UnmanagedType.IDispatch)] object OpenDocument([MarshalAs(UnmanagedType.BStr)] string path,[MarshalAs(UnmanagedType.VariantBool)] bool restore,[MarshalAs(UnmanagedType.VariantBool)] bool silent,[In,Out,MarshalAs(UnmanagedType.BStr)] ref string messages);
}
public static class QaReadAllTable {
 public static object[] Open(object app,string path) {string messages="";object doc=((IQaOpenDocument)app).OpenDocument(path,false,true,ref messages);return new object[]{doc,messages};}
 public static string Read(object source) {
  object value=null; ((IQaReadAllTable)source).GetContents(ref value);
  var a=value as Array;if(a==null)return Convert.ToString(value,CultureInfo.InvariantCulture);
  var sb=new StringBuilder();sb.AppendLine("rows="+a.GetLength(0)+" columns="+a.GetLength(1));
  for(int i=a.GetLowerBound(0);i<=a.GetUpperBound(0);i++) {
   for(int j=a.GetLowerBound(1);j<=a.GetUpperBound(1);j++) {if(j>a.GetLowerBound(1))sb.Append('\t');sb.Append(Convert.ToString(a.GetValue(i,j),CultureInfo.InvariantCulture));}sb.AppendLine();
  }return sb.ToString();
 }
}
"@
$app=New-Object -ComObject 'LiraSapphire.Application.2026'
'COUNT_BEFORE='+$app.DocumentCount
$empty=$null
if($app.DocumentCount -eq 0){$empty=$app.CreateNewDocument('FEM laboratory receiver',5,'',0);$empty.SaveAs(($ResavePath+'.receiver.lir'),0);'CREATED_EMPTY'}
$result=[QaReadAllTable]::Open($app,$InputPath)
$doc=$result[0]
'MESSAGES='+$result[1]
if($null -eq $doc){throw 'Native OpenDocument returned no document'}
'PATH='+$doc.PathName
$report='PATH='+$doc.PathName+"`r`nMESSAGES="+$result[1]+"`r`n"
foreach($type in @(2,3,4,9,10,25,37)) {
 try {
  $t=$doc.AllTables.CreateNewItem($type,$null,0,('QA'+$type),-1)
  $t.RefillFromModel()
  $s=[QaReadAllTable]::Read($t)
  $report+="TABLE=$type`r`n$s`r`n"
 } catch { $report+="TABLE=$type ERROR="+$_.Exception.Message+"`r`n" }
}
$report | Set-Content -Encoding utf8 $ReportPath
$doc.SaveAs($ResavePath,0)
'SAVED='+$doc.PathName
$doc.Close()
if($null -ne $empty){$empty.Close()}
'COUNT_AFTER='+$app.DocumentCount
if($app.DocumentCount -eq 0){$app.UnLock()}
$report
