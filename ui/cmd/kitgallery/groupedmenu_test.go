package main

// groupedMenuCells are the GroupedMenu cells: the two inline specimens.
func groupedMenuCells(want map[cell]bool) {
	for _, st := range groupedMenuStates() {
		want[cell{compGroupedMenu, 0, 0, st}] = true
	}
}
