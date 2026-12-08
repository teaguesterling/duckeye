@dataclass
class Sighting:
    day: str

    @classmethod
    def from_row(cls, row):
        count = int(row)
        return cls(count)


class Survey:
    def add(self, row):
        try:
            seen = Sighting.from_row(row)
        except ValueError:
            return
        self.rows.append(seen)
