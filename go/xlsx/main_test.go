package main

import (
	"archive/zip"
	"path/filepath"
	"reflect"
	"strings"
	"testing"

	"github.com/xuri/excelize/v2"
)

func sales() []Sheet {
	return []Sheet{{
		Name:    "Sales",
		Rows:    [][]any{{"item", "qty", "price", "total"}, {"apple", 3.0, 1.5, "=B2*C2"}, {"pear", 2.0, 2.25, "=B3*C3"}, {nil, nil, nil, "=SUM(D2:D3)"}},
		Header:  true,
		Widths:  []float64{12, 6},
		Formats: map[string]string{"C": "0.00"},
	}, {
		Name: "Notes",
		Rows: [][]any{{"checked", true}},
	}}
}

func TestCreateWritesTheWorkbookAndCalculatesItsFormulas(t *testing.T) {
	path := filepath.Join(t.TempDir(), "out", "sales.xlsx")
	_, created, err := create(t.Context(), nil, CreateInput{Path: path, Sheets: sales()})
	if err != nil {
		t.Fatal(err)
	}
	want := map[string]string{"Sales!D2": "4.5", "Sales!D3": "4.5", "Sales!D4": "9"}
	if !reflect.DeepEqual(created.Calculated, want) {
		t.Errorf("calculated %v, want %v", created.Calculated, want)
	}
	wantSheets := []SheetRange{{"Sales", "A1:D4"}, {"Notes", "A1:B1"}}
	if !reflect.DeepEqual(created.Sheets, wantSheets) || created.Bytes == 0 {
		t.Errorf("created %+v", created)
	}

	f, err := excelize.OpenFile(path)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	if width, _ := f.GetColWidth("Sales", "A"); width != 12 {
		t.Errorf("column A is %v wide", width)
	}
	panes, _ := f.GetPanes("Sales")
	if !panes.Freeze || panes.YSplit != 1 {
		t.Errorf("header row is not frozen: %+v", panes)
	}
	if price, _ := f.GetCellValue("Sales", "C2"); price != "1.50" {
		t.Errorf("C2 displays %q, not with its number format", price)
	}
}

func TestReadCalculatesFormulasExcelizeLeftUncalculated(t *testing.T) {
	path := filepath.Join(t.TempDir(), "sales.xlsx")
	if _, _, err := create(t.Context(), nil, CreateInput{Path: path, Sheets: sales()}); err != nil {
		t.Fatal(err)
	}
	_, got, err := read(t.Context(), nil, ReadInput{Path: path})
	if err != nil {
		t.Fatal(err)
	}
	want := [][]string{{"item", "qty", "price", "total"}, {"apple", "3", "1.50", "4.5"}, {"pear", "2", "2.25", "4.5"}, {"", "", "", "9"}}
	if got.Sheet != "Sales" || got.Range != "A1:D4" || !reflect.DeepEqual(got.Rows, want) {
		t.Errorf("read %s!%s as %v", got.Sheet, got.Range, got.Rows)
	}
	if got.Formulas["D4"] != "SUM(D2:D3)" {
		t.Errorf("formulas %v", got.Formulas)
	}

	_, notes, err := read(t.Context(), nil, ReadInput{Path: path, Sheet: "Notes", Range: "B1"})
	if err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(notes.Rows, [][]string{{"TRUE"}}) {
		t.Errorf("Notes!B1 read as %v", notes.Rows)
	}
}

func TestReadStopsAtMaxRows(t *testing.T) {
	rows := make([][]any, maxRows+10)
	for i := range rows {
		rows[i] = []any{float64(i)}
	}
	path := filepath.Join(t.TempDir(), "long.xlsx")
	if _, _, err := create(t.Context(), nil, CreateInput{Path: path, Sheets: []Sheet{{Name: "Long", Rows: rows}}}); err != nil {
		t.Fatal(err)
	}
	_, got, err := read(t.Context(), nil, ReadInput{Path: path})
	if err != nil {
		t.Fatal(err)
	}
	if len(got.Rows) != maxRows || !got.Truncated {
		t.Errorf("read %d rows, truncated %v", len(got.Rows), got.Truncated)
	}
}

func TestMistakesComeBackAsErrors(t *testing.T) {
	dir := t.TempDir()
	cases := []struct {
		name string
		call func() error
		want string
	}{
		{"no sheets", func() error {
			_, _, err := create(t.Context(), nil, CreateInput{Path: filepath.Join(dir, "a.xlsx")})
			return err
		}, "at least one sheet"},
		{"a nested cell", func() error {
			sheet := Sheet{Name: "S", Rows: [][]any{{[]any{1.0}}}}
			_, _, err := create(t.Context(), nil, CreateInput{Path: filepath.Join(dir, "b.xlsx"), Sheets: []Sheet{sheet}})
			return err
		}, `sheet "S": A1: a cell holds`},
		{"a backwards range", func() error {
			path := filepath.Join(dir, "c.xlsx")
			if _, _, err := create(t.Context(), nil, CreateInput{Path: path, Sheets: sales()}); err != nil {
				return err
			}
			_, _, err := read(t.Context(), nil, ReadInput{Path: path, Range: "D4:A1"})
			return err
		}, "above and left"},
		{"a missing file", func() error {
			_, _, err := read(t.Context(), nil, ReadInput{Path: filepath.Join(dir, "missing.xlsx")})
			return err
		}, "no such file"},
	}
	for _, c := range cases {
		if err := c.call(); err == nil || !strings.Contains(err.Error(), c.want) {
			t.Errorf("%s: got %v, want an error containing %q", c.name, err, c.want)
		}
	}
}

func TestAFormulaThatFailsIsReportedNotFatal(t *testing.T) {
	sheet := Sheet{Name: "S", Rows: [][]any{{"=NOSUCHFUNCTION(1)"}}}
	_, created, err := create(t.Context(), nil, CreateInput{Path: filepath.Join(t.TempDir(), "f.xlsx"), Sheets: []Sheet{sheet}})
	if err != nil {
		t.Fatal(err)
	}
	if !strings.HasPrefix(created.Calculated["S!A1"], "error: ") && created.Calculated["S!A1"] != "#NAME?" {
		t.Errorf("S!A1 calculated as %q", created.Calculated["S!A1"])
	}
}

// form is a workbook such as a customer sends: a styled header, a merged
// title, a dropdown on the answer column, and a second sheet.
func form(t *testing.T, path string) {
	t.Helper()
	f := excelize.NewFile()
	defer f.Close()
	sheet := f.GetSheetName(0)
	for cell, value := range map[string]any{"A1": "Security checklist", "A3": "No.", "B3": "Question", "C3": "Answer", "A4": 1, "B4": "Is data encrypted at rest?", "A5": 2, "B5": "Do you hold ISO 27001?", "C5": "TBD"} {
		if err := f.SetCellValue(sheet, cell, value); err != nil {
			t.Fatal(err)
		}
	}
	if err := f.MergeCell(sheet, "A1", "C2"); err != nil {
		t.Fatal(err)
	}
	fill, err := f.NewStyle(&excelize.Style{Fill: excelize.Fill{Type: "pattern", Pattern: 1, Color: []string{"FFF2CC"}}, Alignment: &excelize.Alignment{WrapText: true}})
	if err != nil {
		t.Fatal(err)
	}
	if err := f.SetCellStyle(sheet, "C4", "C5", fill); err != nil {
		t.Fatal(err)
	}
	dv := excelize.NewDataValidation(true)
	dv.SetSqref("C4:C5")
	if err := dv.SetDropList([]string{"Yes", "No", "TBD"}); err != nil {
		t.Fatal(err)
	}
	if err := f.AddDataValidation(sheet, dv); err != nil {
		t.Fatal(err)
	}
	if _, err := f.NewSheet("Notes"); err != nil {
		t.Fatal(err)
	}
	if err := f.SetCellValue("Notes", "A1", "keep me"); err != nil {
		t.Fatal(err)
	}
	if err := f.SaveAs(path); err != nil {
		t.Fatal(err)
	}
}

func TestUpdateFillsInAFormAndKeepsTheRest(t *testing.T) {
	dir := t.TempDir()
	path, output := filepath.Join(dir, "form.xlsx"), filepath.Join(dir, "out", "form_filled.xlsx")
	form(t, path)

	_, got, err := update(t.Context(), nil, UpdateInput{Path: path, Output: output, Cells: []CellWrite{
		{Sheet: "Sheet1", Cell: "C4", Value: "Yes"},
		{Sheet: "Sheet1", Cell: "C5", Value: "Yes"},
		{Sheet: "Sheet1", Cell: "D4", Value: "=A4+A5"},
	}})
	if err != nil {
		t.Fatal(err)
	}
	if got.Path != output || got.Written != 3 || got.Bytes == 0 {
		t.Errorf("updated %+v", got)
	}
	if want := []Overwritten{{Cell: "Sheet1!C5", Previous: "TBD"}}; !reflect.DeepEqual(got.Overwritten, want) {
		t.Errorf("overwritten %v, want %v", got.Overwritten, want)
	}
	if got.Calculated["Sheet1!D4"] != "3" {
		t.Errorf("calculated %v", got.Calculated)
	}

	before, err := excelize.OpenFile(path)
	if err != nil {
		t.Fatal(err)
	}
	defer before.Close()
	after, err := excelize.OpenFile(output)
	if err != nil {
		t.Fatal(err)
	}
	defer after.Close()
	if answer, _ := after.GetCellValue("Sheet1", "C4"); answer != "Yes" {
		t.Errorf("C4 is %q", answer)
	}
	if original, _ := before.GetCellValue("Sheet1", "C4"); original != "" {
		t.Errorf("the input changed: C4 is %q", original)
	}
	styleBefore, _ := before.GetCellStyle("Sheet1", "C4")
	styleAfter, _ := after.GetCellStyle("Sheet1", "C4")
	if styleBefore == 0 || styleAfter != styleBefore {
		t.Errorf("C4's style went from %d to %d", styleBefore, styleAfter)
	}
	if merged, _ := after.GetMergeCells("Sheet1"); len(merged) != 1 || merged[0].GetStartAxis() != "A1" {
		t.Errorf("merged areas %v", merged)
	}
	if validations, _ := after.GetDataValidations("Sheet1"); len(validations) != 1 || validations[0].Sqref != "C4:C5" {
		t.Errorf("dropdowns %+v", validations)
	}
	if note, _ := after.GetCellValue("Notes", "A1"); note != "keep me" {
		t.Errorf("Notes!A1 is %q", note)
	}
}

func TestUpdateRefusesCellsThatWouldNotShow(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "form.xlsx")
	form(t, path)
	cases := []struct {
		name  string
		input UpdateInput
		want  string
	}{
		{"no cells", UpdateInput{Path: path, Output: path}, "at least one cell"},
		{"another extension", UpdateInput{Path: path, Output: filepath.Join(dir, "form.xlsm"), Cells: []CellWrite{{Sheet: "Sheet1", Cell: "C4", Value: "Yes"}}}, "extension"},
		{"a missing sheet", UpdateInput{Path: path, Output: path, Cells: []CellWrite{{Sheet: "Answers", Cell: "C4", Value: "Yes"}}}, `no sheet "Answers"; the workbook has Sheet1, Notes`},
		{"inside a merged area", UpdateInput{Path: path, Output: path, Cells: []CellWrite{{Sheet: "Sheet1", Cell: "B2", Value: "x"}}}, "merged area A1:C2; write to A1"},
		{"a nested value", UpdateInput{Path: path, Output: path, Cells: []CellWrite{{Sheet: "Sheet1", Cell: "C4", Value: []any{"Yes"}}}}, "Sheet1!C4: a cell holds"},
	}
	for _, c := range cases {
		if _, _, err := update(t.Context(), nil, c.input); err == nil || !strings.Contains(err.Error(), c.want) {
			t.Errorf("%s: got %v, want an error containing %q", c.name, err, c.want)
		}
	}
}

func TestUpdateWithNullClearsACell(t *testing.T) {
	path := filepath.Join(t.TempDir(), "form.xlsx")
	form(t, path)
	if _, _, err := update(t.Context(), nil, UpdateInput{Path: path, Output: path, Cells: []CellWrite{{Sheet: "Sheet1", Cell: "C5", Value: nil}}}); err != nil {
		t.Fatal(err)
	}
	f, err := excelize.OpenFile(path)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	if value, _ := f.GetCellValue("Sheet1", "C5"); value != "" {
		t.Errorf("C5 is %q", value)
	}
}

func TestUpdateKeepsAWorkbooksMacros(t *testing.T) {
	dir := t.TempDir()
	path, output := filepath.Join(dir, "form.xlsm"), filepath.Join(dir, "form_filled.xlsm")
	f := excelize.NewFile()
	// An OLE compound file's signature is all excelize checks.
	vba := append([]byte{0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1}, make([]byte, 504)...)
	if err := f.AddVBAProject(vba); err != nil {
		t.Fatal(err)
	}
	if err := f.SaveAs(path); err != nil {
		t.Fatal(err)
	}
	f.Close()

	if _, _, err := update(t.Context(), nil, UpdateInput{Path: path, Output: output, Cells: []CellWrite{{Sheet: "Sheet1", Cell: "A1", Value: "Yes"}}}); err != nil {
		t.Fatal(err)
	}
	archive, err := zip.OpenReader(output)
	if err != nil {
		t.Fatal(err)
	}
	defer archive.Close()
	for _, entry := range archive.File {
		if entry.Name == "xl/vbaProject.bin" {
			return
		}
	}
	t.Error("the filled-in workbook lost xl/vbaProject.bin")
}
